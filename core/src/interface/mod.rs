use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{
    Terminal,
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout},
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Block, Borders, Paragraph, Wrap},
};
use std::{
    io::{self, Stdout},
    sync::mpsc::{self, TryRecvError},
    thread,
    time::{Duration, Instant},
    sync::OnceLock,
};
use syntect::{
    easy::HighlightLines, highlighting::ThemeSet, parsing::SyntaxSet, util::LinesWithEndings,
};

use crate::PapiCore;
use crate::modules::{
    cortex::worker::{CortexResearchWorker, FetchedResearchTask, ResearchWorkerOutcome},
    resources::monitor::{ResourceMonitor, ResourceMonitorEvent},
    system::PapiConfig,
};

type PapiTerminal = Terminal<CrosstermBackend<Stdout>>;

struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
    }
}

struct Message {
    from_user: bool,
    content: String,
    rendered: Vec<Line<'static>>,
}

pub fn launch() -> Result<(), Box<dyn std::error::Error>> {
    let config = PapiConfig::for_root("/mnt/papi");
    let min_available_ram_bytes = config.min_available_ram_bytes;
    let mut papi = PapiCore::initialize(config)?;

    println!("Starting PAPI Assistant...");
    papi.start_assistant()?;

    let monitor = ResourceMonitor::start(
        min_available_ram_bytes,
        Duration::from_secs(5),
    )?;

    enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen)?;

    let _guard = TerminalGuard;

    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;

    let result = run_interface(&mut terminal, &mut papi, &monitor);
    let monitor_result = monitor.shutdown();
    let shutdown_result = papi.shutdown();

    result?;
    monitor_result?;
    shutdown_result?;

    Ok(())
}

fn run_interface(
    terminal: &mut PapiTerminal,
    papi: &mut PapiCore,
    monitor: &ResourceMonitor,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut messages = vec![Message {
        from_user: false,
        content: "Hello. PAPI Assistant is online. What shall we work on?".into(),
        rendered: render_markdown("Hello. PAPI Assistant is online. What shall we work on?"),
    }];

    let mut input = String::new();
    let mut scroll: u16 = 0;
    let mut status = "ONLINE";
    let mut status_detail: Option<String> = None;
    let worker = CortexResearchWorker::new();
    let (fetch_tx, fetch_rx) = mpsc::sync_channel(1);
    let mut fetch_in_progress = false;
    let mut fetched_ready: Option<FetchedResearchTask> = None;
    let mut retry_after: Option<Instant> = None;

    loop {
        // Apply only the newest resource state on the Core-owning thread.
        loop {
            match monitor.try_recv() {
                Ok(ResourceMonitorEvent::Snapshot(snapshot)) => {
                    papi.apply_resource_snapshot(&snapshot);
                }
                Ok(ResourceMonitorEvent::Error(error)) => {
                    status_detail = Some(format!("Resource monitor: {error}"));
                }
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }

        if fetch_in_progress {
            match fetch_rx.try_recv() {
                Ok(Ok(fetched)) => {
                    fetch_in_progress = false;
                    fetched_ready = Some(fetched);
                    status = "RESEARCH READY";
                    status_detail = None;
                }
                Ok(Err(error)) => {
                    fetch_in_progress = false;
                    retry_after = Some(Instant::now() + Duration::from_secs(60));
                    status = "RESEARCH PAUSED";
                    status_detail = Some(format!("Research fetch failed: {error}"));
                }
                Err(TryRecvError::Disconnected) => {
                    fetch_in_progress = false;
                    retry_after = Some(Instant::now() + Duration::from_secs(60));
                    status = "RESEARCH PAUSED";
                    status_detail = Some("Research worker stopped before returning a result.".into());
                }
                Err(TryRecvError::Empty) => {}
            }
        }

        // User input always wins. Do not begin model inference while keys are
        // waiting or the user is composing a message.
        if fetched_ready.is_some()
            && papi.resources.background_learning_allowed()
            && input.is_empty()
            && !event::poll(Duration::ZERO)?
        {
            if let Some(fetched) = fetched_ready.take() {
                // Inference is synchronous here, so setting a status immediately
                // before it would not be rendered until inference has finished.
                let outcome = worker.persist_fetched(papi, fetched, false);
                match outcome {
                    ResearchWorkerOutcome::Completed { subject, topic, source_count, claim_count } => {
                        retry_after = None;
                        status = "ONLINE";
                        status_detail = Some(format!(
                            "Cortex saved {claim_count} claims about {subject}/{topic} from {source_count} sources."
                        ));
                    }
                    ResearchWorkerOutcome::Failed { subject, topic, error } => {
                        retry_after = Some(Instant::now() + Duration::from_secs(60));
                        status = "RESEARCH PAUSED";
                        status_detail = Some(format!(
                            "Cortex could not save {subject}/{topic}: {error}"
                        ));
                    }
                    ResearchWorkerOutcome::Paused => {
                        // The queue entry remains persistent; the next pass
                        // can fetch it again after the resource gate recovers.
                        retry_after = Some(Instant::now() + Duration::from_secs(5));
                        status = "ONLINE";
                        status_detail = Some("Research paused because resources became unavailable.".into());
                    }
                    ResearchWorkerOutcome::Idle => {
                        status = "ONLINE";
                    }
                }
            }
        }

        // Web search and page retrieval run on a detached, bounded worker.
        // The Assistant model is never touched from this thread.
        if !fetch_in_progress
            && fetched_ready.is_none()
            && retry_after.is_none_or(|deadline| Instant::now() >= deadline)
        {
            if let Some(task) = papi.next_cortex_research_task(false) {
                fetch_in_progress = true;
                status = "RESEARCHING";
                let worker = worker.clone();
                let sender = fetch_tx.clone();
                thread::spawn(move || {
                    let _ = sender.send(worker.fetch_task(task));
                });
            }
        }

        draw_interface(terminal, &messages, &input, scroll, status, status_detail.as_deref())?;

        if !event::poll(Duration::from_millis(100))? {
            continue;
        }

        let Event::Key(key) = event::read()? else {
            continue;
        };

        if key.kind != KeyEventKind::Press {
            continue;
        }

        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            break;
        }

        match key.code {
            KeyCode::Esc => break,

            KeyCode::Enter => {
                let prompt = input.trim().to_string();

                if prompt.is_empty() {
                    continue;
                }

                if prompt == "/exit" {
                    break;
                }

                if prompt == "/clear" {
                    messages.clear();
                    input.clear();
                    scroll = 0;
                    continue;
                }

                messages.push(Message {
                    from_user: true,
                    content: prompt.clone(),
                    rendered: render_markdown(&prompt),
                });

                input.clear();
                scroll = 0;
                status = "THINKING";

                draw_interface(terminal, &messages, &input, scroll, status, status_detail.as_deref())?;

                match papi.ask(&prompt) {
                    Ok(response) => {
                        // Create an empty PAPI message first.
                        messages.push(Message {
                            from_user: false,
                            content: String::new(),
                            rendered: Vec::new(),
                        });

                        status = "WRITING";

                        // Draw the empty message.
                        draw_interface(terminal, &messages, &input, scroll, status, status_detail.as_deref())?;

                        // Reveal the response character by character.
                        let characters: Vec<char> = response.chars().collect();

                        // Batch updates: avoid a full terminal redraw for every few characters.
                        for chunk in characters.chunks(48) {
                            if let Some(message) = messages.last_mut() {
                                message.content.extend(chunk);
                                message.rendered = render_markdown(&message.content);
                            }

                            draw_interface(terminal, &messages, &input, scroll, status, status_detail.as_deref())?;

                            std::thread::sleep(Duration::from_millis(12));
                        }
                    }

                    Err(error) => {
                        messages.push(Message {
                            from_user: false,
                            content: format!("Error: {error}"),
                            rendered: render_markdown(&format!("Error: {error}")),
                        });
                    }
                }

                status = "ONLINE";
            }

            KeyCode::Char(character) => {
                input.push(character);
            }

            KeyCode::Backspace => {
                input.pop();
            }

            KeyCode::Up => {
                scroll = scroll.saturating_add(1);
            }

            KeyCode::Down => {
                scroll = scroll.saturating_sub(1);
            }

            _ => {}
        }
    }

    Ok(())
}

fn draw_interface(
    terminal: &mut PapiTerminal,
    messages: &[Message],
    input: &str,
    scroll: u16,
    status: &str,
    status_detail: Option<&str>,
) -> io::Result<()> {
    terminal.draw(|frame| {
        let area = frame.area();

        let layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(9),
                Constraint::Min(5),
                Constraint::Length(3),
                Constraint::Length(2),
            ])
            .split(area);

        let header = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(72), Constraint::Percentage(28)])
            .split(layout[0]);

        let title = Paragraph::new(vec![
            Line::from(vec![
                Span::styled(
                    " PAPI ",
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    "// POWERS AI, POWERS INTELLIGENCE",
                    Style::default()
                        .fg(Color::White)
                        .add_modifier(Modifier::BOLD),
                ),
            ]),
            Line::from(""),
            Line::from(Span::styled(
                " Local Intelligence Environment",
                Style::default().fg(Color::Gray),
            )),
            Line::from(Span::styled(
                " Powered by local intelligence.",
                Style::default().fg(Color::Magenta),
            )),
        ])
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Cyan)),
        );

        let tux_face = match status {
            "THINKING" => "|o_O |",
            "WRITING" => "|^_^ |",
            _ => "|o_o |",
        };

        let tux_art = vec![
            Line::from("       .--."),
            Line::from(format!("      {tux_face}")),
            Line::from("      |:_/ |"),
            Line::from("     //   \\ \\"),
            Line::from("    (|     | )"),
            Line::from("   /'\\_   _/`\\"),
            Line::from("   \\___)=(___/"),
        ];

        let tux = Paragraph::new(tux_art)
            .style(
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            )
            .block(
                Block::default()
                    .title(Span::styled(
                        format!(" TUX // {status} "),
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(Modifier::BOLD),
                    ))
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(Color::Magenta)),
            );

        frame.render_widget(title, header[0]);
        frame.render_widget(tux, header[1]);

        let mut lines: Vec<Line> = Vec::new();

        for message in messages {
            let (name, color) = if message.from_user {
                ("YOU", Color::Yellow)
            } else {
                ("PAPI", Color::Cyan)
            };

            lines.push(Line::from(vec![Span::styled(
                format!(" ◆ {name} "),
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            )]));

            lines.extend(message.rendered.iter().cloned());
            lines.push(Line::from(""));
        }

        let conversation = Paragraph::new(Text::from(lines))
            .wrap(Wrap { trim: false })
            .scroll((scroll, 0))
            .block(
                Block::default()
                    .title(" Conversation ")
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(Color::Blue)),
            );

        frame.render_widget(conversation, layout[1]);

        let cursor = if input.len() % 2 == 0 { "█" } else { " " };

        let input_text = format!("{input}{cursor}");

        let input_box = Paragraph::new(input_text)
            .style(Style::default().fg(Color::White))
            .block(
                Block::default()
                    .title(" Message ")
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(Color::Cyan)),
            );

        frame.render_widget(input_box, layout[2]);

        let status_line = Line::from(vec![
            Span::styled(
                format!(" ● {status} "),
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                " | Qwen3-4B | LOCAL MODE | /exit | /clear",
                Style::default().fg(Color::Gray),
            ),
        ]);

        let detail_line = status_detail.unwrap_or("Ready for your next instruction.");
        let footer = Paragraph::new(vec![
            status_line,
            Line::from(Span::styled(
                format!("   {detail_line}"),
                Style::default().fg(if status_detail.is_some() { Color::Yellow } else { Color::DarkGray }),
            )),
        ]).wrap(Wrap { trim: true });
        frame.render_widget(footer, layout[3]);
    })?;

    Ok(())
}

fn render_markdown(content: &str) -> Vec<Line<'static>> {
    let mut output = Vec::new();
    let mut in_code = false;
    let mut language = String::new();
    let mut code = String::new();

    static SYNTAX_SET: OnceLock<SyntaxSet> = OnceLock::new();
    static THEME_SET: OnceLock<ThemeSet> = OnceLock::new();
    let syntax_set = SYNTAX_SET.get_or_init(SyntaxSet::load_defaults_newlines);
    let theme_set = THEME_SET.get_or_init(ThemeSet::load_defaults);

    for line in content.lines() {
        if line.starts_with("```") {
            if in_code {
                output.extend(highlight_code(&code, &language, &syntax_set, &theme_set));
                code.clear();
                language.clear();
                in_code = false;
            } else {
                language = line.trim_start_matches('`').trim().to_string();
                in_code = true;
            }
            continue;
        }

        if in_code {
            code.push_str(line);
            code.push('\n');
            continue;
        }

        if line.starts_with("# ") {
            output.push(Line::from(Span::styled(
                line.trim_start_matches("# ").to_string(),
                Style::default()
                    .fg(Color::Magenta)
                    .add_modifier(Modifier::BOLD),
            )));
        } else if line.starts_with("## ") {
            output.push(Line::from(Span::styled(
                line.trim_start_matches("## ").to_string(),
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            )));
        } else if line.starts_with("- ") || line.starts_with("* ") {
            output.push(Line::from(vec![
                Span::styled("  • ", Style::default().fg(Color::Cyan)),
                Span::raw(line[2..].to_string()),
            ]));
        } else {
            output.push(Line::from(line.to_string()));
        }
    }

    if in_code {
        output.extend(highlight_code(&code, &language, &syntax_set, &theme_set));
    }

    output
}

fn highlight_code(
    code: &str,
    language: &str,
    syntax_set: &SyntaxSet,
    theme_set: &ThemeSet,
) -> Vec<Line<'static>> {
    let syntax = syntax_set
        .find_syntax_by_token(language)
        .unwrap_or_else(|| syntax_set.find_syntax_plain_text());

    let theme = &theme_set.themes["base16-ocean.dark"];
    let mut highlighter = HighlightLines::new(syntax, theme);
    let mut output = Vec::new();

    for line in LinesWithEndings::from(code) {
        if let Ok(ranges) = highlighter.highlight_line(line, syntax_set) {
            let spans = ranges
                .into_iter()
                .map(|(style, text)| {
                    Span::styled(
                        text.to_string(),
                        Style::default().fg(Color::Rgb(
                            style.foreground.r,
                            style.foreground.g,
                            style.foreground.b,
                        )),
                    )
                })
                .collect::<Vec<_>>();

            output.push(Line::from(spans));
        }
    }

    output
}
