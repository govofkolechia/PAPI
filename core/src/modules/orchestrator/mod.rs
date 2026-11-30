use crate::modules::runtime::ModelId;

/// The AI departments available in PAPI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Department {
    Assistant,
    Code,
    Lab,
    Characters,
}

/// Routes requests to the appropriate AI department.
#[derive(Debug, Default)]
pub struct AiOrchestrator {
    routes: std::collections::HashMap<Department, ModelId>,
}

impl AiOrchestrator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Assign a model to a department.
    pub fn assign_model(&mut self, department: Department, model_id: ModelId) {
        self.routes.insert(department, model_id);
    }

    /// Retrieve the model assigned to a department.
    pub fn model_for(&self, department: Department) -> Option<&ModelId> {
        self.routes.get(&department)
    }

    /// Remove a department's model assignment.
    pub fn remove_route(&mut self, department: Department) -> Option<ModelId> {
        self.routes.remove(&department)
    }

    /// Check whether a department has an assigned model.
    pub fn has_route(&self, department: Department) -> bool {
        self.routes.contains_key(&department)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assigns_and_finds_department_model() {
        let mut orchestrator = AiOrchestrator::new();
        let model = ModelId("assistant-4b".into());

        orchestrator.assign_model(Department::Assistant, model.clone());

        assert_eq!(orchestrator.model_for(Department::Assistant), Some(&model));
    }

    #[test]
    fn departments_have_independent_routes() {
        let mut orchestrator = AiOrchestrator::new();

        orchestrator.assign_model(Department::Assistant, ModelId("assistant-4b".into()));

        orchestrator.assign_model(Department::Code, ModelId("code-7b".into()));

        assert_ne!(
            orchestrator.model_for(Department::Assistant),
            orchestrator.model_for(Department::Code)
        );
    }

    #[test]
    fn removes_department_route() {
        let mut orchestrator = AiOrchestrator::new();

        orchestrator.assign_model(Department::Lab, ModelId("lab-model".into()));

        assert!(orchestrator.has_route(Department::Lab));

        orchestrator.remove_route(Department::Lab);

        assert!(!orchestrator.has_route(Department::Lab));
    }
}
