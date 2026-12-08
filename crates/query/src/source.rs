//! The component reads that [`graph::Query`] does not carry.

use graph::{Component, ComponentId, ComponentLink, Description, Reader, Result};

/// Component rows, their descriptions and the links between them.
pub trait ComponentSource {
    fn component(&self, id: ComponentId) -> Result<Option<Component>>;
    fn description(&self, id: ComponentId) -> Result<Option<Description>>;
    fn component_links(&self, parent: Option<ComponentId>) -> Result<Vec<ComponentLink>>;
}

impl ComponentSource for Reader {
    fn component(&self, id: ComponentId) -> Result<Option<Component>> {
        Reader::component(self, id)
    }

    fn description(&self, id: ComponentId) -> Result<Option<Description>> {
        Reader::description(self, id)
    }

    fn component_links(&self, parent: Option<ComponentId>) -> Result<Vec<ComponentLink>> {
        Reader::component_links(self, parent)
    }
}
