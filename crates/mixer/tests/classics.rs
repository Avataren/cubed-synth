//! The patches of the classic synths are what their source, the example `classics`, writes.

#![cfg(feature = "songs")]

#[path = "../examples/classics/main.rs"]
mod classics;

#[test]
fn the_patches_of_the_classics_are_the_ones_their_source_writes() {
    for (path, written) in classics::written() {
        let file = std::fs::read_to_string(&path).unwrap();
        assert!(
            file == written,
            "{} is not up to date: run the example classics",
            path.display()
        );
    }
}
