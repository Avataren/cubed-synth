//! What of a patch keeps time with the song.

use serde_json::Value;

use super::PatchDoc;
use crate::catalog::node_spec;

/// The parameter by which every node and effect that can follow the tempo is told to: a switch, or
/// a choice of ways whose first is not to.
const SYNC: &str = "tempo_sync";

impl PatchDoc {
    /// Whether a node of the patch's voices follows the song's tempo, so that a note sounds
    /// different at another one. (Effects do not count: they are beside the notes.)
    pub fn notes_follow_tempo(&self) -> bool {
        self.nodes().iter().any(|node| {
            let is_on = |key: &str| match self.get_param(&node.id, key) {
                Ok(Value::Bool(on)) => on,
                Ok(value) => value.as_f64().is_some_and(|x| x != 0.0),
                Err(_) => false,
            };
            let spec = node_spec(&node.type_name);
            let voice = spec.is_some_and(|s| !s.is_effect() && s.param(SYNC).is_some());
            // (What would follow it has to be in use.)
            let used = match node.type_name.as_str() {
                "stages" => is_on("mode"),
                "acid" => is_on("pattern"),
                "opl" => is_on("rows"),
                _ => true,
            };
            voice && used && is_on(SYNC)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_patch_says_whether_its_notes_follow_the_tempo() {
        let mut doc = PatchDoc::new("steps");
        assert!(!doc.notes_follow_tempo());
        // An arpeggiator does from the start.
        let id = doc.add_node("arpeggiator").unwrap();
        assert!(doc.notes_follow_tempo());
        doc.remove_node(&id).unwrap();
        for (kind, use_it) in [("stages", "mode"), ("acid", "pattern"), ("opl", "rows")] {
            let id = doc.add_node(kind).unwrap();
            // As an envelope, and as a bass or a chip that plays its keys, it has no steps.
            assert!(!doc.notes_follow_tempo(), "{kind}");
            doc.set_param(&id, use_it, &json!(1)).unwrap();
            // New steps follow it; those of a stored patch, which says nothing of it, do not. (A
            // chip's go by the second until somebody says otherwise.)
            if kind == "opl" {
                assert!(!doc.notes_follow_tempo(), "{kind}");
                doc.set_param(&id, SYNC, &json!(1)).unwrap();
            }
            assert!(doc.notes_follow_tempo(), "{kind}");
            doc.set_param(&id, SYNC, &json!(0)).unwrap();
            assert!(!doc.notes_follow_tempo(), "{kind}");
        }
    }
}
