//! Manifest validation unit tests.

use lapidary_plugin_api::manifest::*;

fn kind(id: &str) -> Kind {
    Kind {
        id: id.into(),
        fields: vec![],
        state: StateConfig::default(),
        primary: true,
    }
}

fn manifest(kinds: Vec<Kind>, relations: Vec<Relation>) -> Manifest {
    Manifest {
        id: "test".into(),
        name: "Test".into(),
        attribution: None,
        views: vec![],
        kinds,
        relations,
        config: vec![],
    }
}

#[test]
fn valid_manifest_passes() {
    let m = manifest(
        vec![kind("show"), kind("character")],
        vec![Relation {
            id: "appears-in".into(),
            from_kind: "character".into(),
            to_kind: "show".into(),
        }],
    );
    assert!(m.validate().is_ok());
}

#[test]
fn duplicate_kind_rejected() {
    let m = manifest(vec![kind("show"), kind("show")], vec![]);
    assert!(matches!(m.validate(), Err(ManifestError::DuplicateKind(k)) if k == "show"));
}

#[test]
fn relation_to_unknown_kind_rejected() {
    let m = manifest(
        vec![kind("show")],
        vec![Relation {
            id: "appears-in".into(),
            from_kind: "character".into(),
            to_kind: "show".into(),
        }],
    );
    assert!(matches!(m.validate(), Err(ManifestError::UnknownRelationKind { .. })));
}

#[test]
fn enum_custom_state_needs_values() {
    let mut k = kind("pr");
    k.state.custom.push(CustomStateField {
        id: "priority".into(),
        field_type: CustomStateType::Enum,
        values: vec![],
    });
    let m = manifest(vec![k], vec![]);
    assert!(matches!(m.validate(), Err(ManifestError::EnumWithoutValues { .. })));
}

#[test]
fn candidate_round_trips_as_json() {
    use lapidary_plugin_api::Candidate;
    let candidate = Candidate {
        reference: "movie:603".into(),
        kind: "movie".into(),
        title: "The Matrix".into(),
        subtitle: Some("1999".into()),
    };
    let back: Candidate =
        serde_json::from_str(&serde_json::to_string(&candidate).unwrap()).unwrap();
    assert_eq!(back.reference, candidate.reference);
    assert_eq!(back.subtitle.as_deref(), Some("1999"));
}

#[test]
fn contract_types_round_trip_as_json() {
    use lapidary_plugin_api::{EntityIn, SearchDoc};
    let entity = EntityIn {
        kind: "show".into(),
        external_id: "tmdb:4815".into(),
        fields: serde_json::json!({ "title": "Lost" }),
        search: SearchDoc { high: "Lost".into(), ..Default::default() },
    };
    let json = serde_json::to_string(&entity).unwrap();
    let back: EntityIn = serde_json::from_str(&json).unwrap();
    assert_eq!(back.external_id, entity.external_id);
}
