use super::{Publication, commit_error, publication_cleanup};
use crate::error::{Issue, Stage};
use std::io;

#[test]
fn commit_collision_and_unknown_outcomes_are_distinct() {
    let collision = commit_error("write_image", io::ErrorKind::AlreadyExists.into());
    assert_eq!(collision.publication(), Publication::NotCommitted);
    assert_eq!(collision.diagnostic().unwrap().issue, Issue::TargetExists);

    let uncertain = commit_error(
        "write_image",
        io::Error::other("commit completion unavailable"),
    );
    assert_eq!(uncertain.publication(), Publication::Unknown);
    assert_eq!(uncertain.diagnostic().unwrap().stage, Stage::Commit);
}

#[test]
fn cleanup_evidence_preserves_the_primary_publication_outcome() {
    let cleanup = |committed| {
        publication_cleanup(
            "write_image",
            io::ErrorKind::PermissionDenied.into(),
            committed,
        )
    };
    let committed = cleanup(true);
    assert_eq!(committed.publication(), Publication::Committed);
    assert_eq!(committed.diagnostic().unwrap().stage, Stage::Cleanup);

    let combined = commit_error(
        "write_image",
        io::Error::other("commit completion unavailable"),
    )
    .with_source(cleanup(false));
    assert_eq!(combined.publication(), Publication::Unknown);
    assert_eq!(
        combined.source().unwrap().diagnostic().unwrap().stage,
        Stage::Cleanup
    );
}
