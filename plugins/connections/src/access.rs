//! Space isolation (ADR 0046 Section 2) on `opensecond-rebac`.
//!
//! Each bindable object (`connection`, `chrome_profile`, `device`, `provider_account`) has a
//! `space` relation and a computed `usable_from = space`. Binding one to a Space writes
//! `<object>#space@space:<id>`; "All Spaces" is one tuple per Space, never a wildcard, so making
//! a Space widens nothing. The tuples are the rows of `space_bindings`, hydrated into a
//! [`TupleStore`] for each check.
//!
//! An object with no binding of its own is usable from the Personal Space only: every server had
//! only that Space before bindings existed, so nothing it could do before is taken away, and
//! nothing reaches a new Space until the owner binds it there.

use std::collections::BTreeSet;

use opensecond_core::SpaceId;
use opensecond_rebac::{
    EvalConfig, Evaluator, NamespaceSchema, ObjectRef, RelationName, RewriteExpr, SchemaRegistry,
    SubjectRef, TupleKey, TupleStore, TypeName,
};

/// The object types a Space can bind.
pub const BINDABLE: [&str; 4] = ["connection", "chrome_profile", "device", "provider_account"];

const SPACE: &str = "space";
const USABLE_FROM: &str = "usable_from";

/// The Space schema and its checks.
#[derive(Debug)]
pub struct SpaceAccess {
    schema: SchemaRegistry,
}

/// Why a check could not be made: a schema, id or evaluation error from the library. Callers
/// treat it as a refusal (fail closed).
#[derive(Debug, thiserror::Error)]
#[error("space check failed: {0}")]
pub struct AccessError(String);

fn fail(error: impl std::fmt::Display) -> AccessError {
    AccessError(error.to_string())
}

impl SpaceAccess {
    /// The schema: `space`, and each bindable type with `space` and `usable_from`.
    ///
    /// # Errors
    ///
    /// [`AccessError`] if the library refuses the schema (never, for this fixed one).
    pub fn new() -> Result<Self, AccessError> {
        let rel = |name: &str| RelationName::new(name).map_err(fail);
        let mut schema = SchemaRegistry::new()
            .with_namespace(NamespaceSchema::new(TypeName::new(SPACE).map_err(fail)?))
            .map_err(fail)?;
        for ty in BINDABLE {
            schema = schema
                .with_namespace(
                    NamespaceSchema::new(TypeName::new(ty).map_err(fail)?)
                        .with_relation(rel(SPACE)?, RewriteExpr::this())
                        .map_err(fail)?
                        .with_relation(rel(USABLE_FROM)?, RewriteExpr::computed(rel(SPACE)?))
                        .map_err(fail)?,
                )
                .map_err(fail)?;
        }
        Ok(Self { schema })
    }

    /// The tuples of `bindings` (`(object, Space)` rows), and the objects that have any.
    ///
    /// # Errors
    ///
    /// [`AccessError`] for a stored object the library can't read.
    pub fn hydrate(
        bindings: &[(String, SpaceId)],
    ) -> Result<(TupleStore, BTreeSet<String>), AccessError> {
        let mut store = TupleStore::new();
        let mut bound = BTreeSet::new();
        let mut tuples = Vec::with_capacity(bindings.len());
        for (object, space) in bindings {
            tuples.push(TupleKey::parse(&tuple(object, *space)).map_err(fail)?);
            bound.insert(object.clone());
        }
        store.write(tuples, []).map_err(fail)?;
        Ok((store, bound))
    }

    /// Whether `object` is usable from `space`, given the hydrated `tuples` and the `bound`
    /// objects: through its own bindings, or (with none) from the Personal Space only.
    ///
    /// # Errors
    ///
    /// [`AccessError`] when the check can't be made; the caller refuses then.
    pub fn usable_from(
        &self,
        tuples: &TupleStore,
        bound: &BTreeSet<String>,
        object: &str,
        space: SpaceId,
    ) -> Result<bool, AccessError> {
        if !bound.contains(object) {
            return Ok(space == SpaceId::PERSONAL);
        }
        let evaluator = Evaluator::new(&self.schema, EvalConfig::default()).map_err(fail)?;
        let subject = SubjectRef::direct(SPACE, space.get().to_string()).map_err(fail)?;
        let relation = RelationName::new(USABLE_FROM).map_err(fail)?;
        let object = ObjectRef::parse(object).map_err(fail)?;
        Ok(evaluator
            .check(tuples, &subject, &relation, &object, None)
            .map_err(fail)?
            .allowed)
    }
}

/// The tuple binding `object` to `space`.
#[must_use]
pub fn tuple(object: &str, space: SpaceId) -> String {
    format!("{object}#{SPACE}@{SPACE}:{}", space.get())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_bound_to_one_space_is_refused_from_another() {
        let access = SpaceAccess::new().unwrap();
        let office = SpaceId::new(2);
        let bindings = vec![
            ("chrome_profile:1".to_owned(), SpaceId::PERSONAL),
            ("chrome_profile:2".to_owned(), office),
            ("device:hands".to_owned(), SpaceId::PERSONAL),
            ("device:hands".to_owned(), office),
        ];
        let (tuples, bound) = SpaceAccess::hydrate(&bindings).unwrap();
        let check =
            |object: &str, space| access.usable_from(&tuples, &bound, object, space).unwrap();
        // A Office room never reaches the Personal profile, and the other way round.
        assert!(!check("chrome_profile:1", office));
        assert!(check("chrome_profile:1", SpaceId::PERSONAL));
        assert!(check("chrome_profile:2", office));
        assert!(!check("chrome_profile:2", SpaceId::PERSONAL));
        // Bound to both: usable from both, and from no third Space made later.
        assert!(check("device:hands", office));
        assert!(!check("device:hands", SpaceId::new(3)));
        // Unbound: the Personal Space only.
        assert!(check("connection:slack/acme", SpaceId::PERSONAL));
        assert!(!check("connection:slack/acme", office));
    }

    #[test]
    fn a_stored_object_the_library_refuses_fails_closed() {
        assert!(SpaceAccess::hydrate(&[("not an object".to_owned(), SpaceId::PERSONAL)]).is_err());
    }
}
