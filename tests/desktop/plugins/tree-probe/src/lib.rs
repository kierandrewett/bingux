//! `tree-probe::nodes`: every node of the compositor's tree as JSON, for the session tests that check what a plugin left behind.
//!
//! A plugin that stops must take what it drew with it. A session test loads this plugin next to the one under test, reads the tree
//! before the plugin starts and after it has been switched off, and the two must be the same: `gnoblinctl` has no verb that lists
//! the tree's nodes, and the plugin's own status says only what the plugin believes. The answer is a JSON array, depth first, one
//! object a node: `id`, `class`, `name` (empty when the node has none), `parent` (0 for the root) and, where the class has them,
//! `x`, `y`, `width` and `height`. It is not shipped.

use gnoblin::Val;
use gnoblin::tree::Node;
use serde_json::{Value, json};

/// The node as a JSON object, and its children after it.
fn walk(node: &Node, parent: u64, out: &mut Vec<Value>) -> gnoblin::Result<()> {
    let mut row = serde_json::Map::new();
    row.insert("id".into(), json!(node.id().0));
    row.insert("class".into(), json!(node.class_name()?));
    row.insert(
        "name".into(),
        json!(node.get_text("name").unwrap_or_default()),
    );
    row.insert("parent".into(), json!(parent));
    for property in ["x", "y", "width", "height"] {
        if let Ok(value) = node.get_f64(property) {
            row.insert(property.into(), json!(value));
        }
    }
    out.push(Value::Object(row));
    for child in node.children()? {
        walk(&child, node.id().0, out)?;
    }
    Ok(())
}

#[gnoblin::main]
fn main(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    let host = g.host().clone();
    g.host().export("tree-probe::nodes", move |_| {
        let mut rows = Vec::new();
        walk(&host.root()?, 0, &mut rows)?;
        Ok(Val::Text(Value::Array(rows).to_string()))
    })?;
    Ok(())
}
