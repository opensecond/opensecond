//! Sealed-session `OpenAPI` status-coverage shard (`server_sealed`), verifying every documented
//! status for the sealed pairing endpoints (CPace, and the account join) while keeping
//! `opensecond_sealed`/`tokio_tungstenite` test unwind tables isolated from `tests/server`.

use crate::openapi_common::{Covered, OpenApiShard, assert_shard_covered};

const COVERED: &[Covered] = &[
    Covered {
        method: "POST",
        path: opensecond_api::sealed::PAIR_START,
        status: 200,
        name: "a_sealed_pairing_pairs_through_its_two_routes",
        test: crate::sealed::a_sealed_pairing_pairs_through_its_two_routes,
    },
    Covered {
        method: "POST",
        path: opensecond_api::sealed::PAIR_FINISH,
        status: 200,
        name: "a_sealed_pairing_pairs_through_its_two_routes",
        test: crate::sealed::a_sealed_pairing_pairs_through_its_two_routes,
    },
    Covered {
        method: "POST",
        path: opensecond_api::sealed::PAIR_START,
        status: 400,
        name: "sealed_pairing_refuses_what_breaks_its_rules",
        test: crate::sealed::sealed_pairing_refuses_what_breaks_its_rules,
    },
    Covered {
        method: "POST",
        path: opensecond_api::sealed::PAIR_START,
        status: 401,
        name: "sealed_pairing_refuses_what_breaks_its_rules",
        test: crate::sealed::sealed_pairing_refuses_what_breaks_its_rules,
    },
    Covered {
        method: "POST",
        path: opensecond_api::sealed::PAIR_FINISH,
        status: 400,
        name: "sealed_pairing_refuses_what_breaks_its_rules",
        test: crate::sealed::sealed_pairing_refuses_what_breaks_its_rules,
    },
    Covered {
        method: "POST",
        path: opensecond_api::sealed::PAIR_FINISH,
        status: 401,
        name: "sealed_pairing_refuses_what_breaks_its_rules",
        test: crate::sealed::sealed_pairing_refuses_what_breaks_its_rules,
    },
    Covered {
        method: "POST",
        path: opensecond_api::sealed::PAIR_START,
        status: 429,
        name: "sealed_pairing_counts_on_the_wrong_code_brake",
        test: crate::sealed::sealed_pairing_counts_on_the_wrong_code_brake,
    },
    Covered {
        method: "POST",
        path: opensecond_api::sealed::PAIR_ACCOUNT,
        status: 200,
        name: "a_device_of_this_home_joins_with_its_runner_and_no_code",
        test: crate::join::a_device_of_this_home_joins_with_its_runner_and_no_code,
    },
    Covered {
        method: "POST",
        path: opensecond_api::sealed::PAIR_ACCOUNT,
        status: 400,
        name: "a_join_needs_a_directory_a_pairing_session_and_one_try",
        test: crate::join::a_join_needs_a_directory_a_pairing_session_and_one_try,
    },
    Covered {
        method: "POST",
        path: opensecond_api::sealed::PAIR_ACCOUNT,
        status: 401,
        name: "a_join_is_refused_unless_the_directory_vouches_for_both",
        test: crate::join::a_join_is_refused_unless_the_directory_vouches_for_both,
    },
    Covered {
        method: "POST",
        path: opensecond_api::sealed::PAIR_ACCOUNT,
        status: 403,
        name: "a_join_is_refused_unless_the_directory_vouches_for_both",
        test: crate::join::a_join_is_refused_unless_the_directory_vouches_for_both,
    },
    Covered {
        method: "POST",
        path: opensecond_api::sealed::PAIR_ACCOUNT,
        status: 404,
        name: "a_join_needs_a_directory_a_pairing_session_and_one_try",
        test: crate::join::a_join_needs_a_directory_a_pairing_session_and_one_try,
    },
    Covered {
        method: "POST",
        path: opensecond_api::sealed::PAIR_ACCOUNT,
        status: 503,
        name: "a_join_is_refused_unless_the_directory_vouches_for_both",
        test: crate::join::a_join_is_refused_unless_the_directory_vouches_for_both,
    },
    Covered {
        method: "POST",
        path: opensecond_api::sealed::PAIR_ACCOUNT,
        status: 200,
        name: "a_client_of_the_account_pairs_with_no_code_and_no_place_in_the_directory",
        test: crate::join::a_client_of_the_account_pairs_with_no_code_and_no_place_in_the_directory,
    },
    Covered {
        method: "POST",
        path: opensecond_api::sealed::PAIR_ACCOUNT,
        status: 403,
        name: "a_client_is_refused_unless_this_machine_is_a_home_of_the_account",
        test: crate::join::a_client_is_refused_unless_this_machine_is_a_home_of_the_account,
    },
    Covered {
        method: "POST",
        path: opensecond_api::sealed::PAIR_ACCOUNT,
        status: 503,
        name: "a_client_is_told_to_retry_when_the_directory_is_unreachable",
        test: crate::join::a_client_is_told_to_retry_when_the_directory_is_unreachable,
    },
    Covered {
        method: "POST",
        path: opensecond_api::sealed::PAIR_ACCOUNT,
        status: 403,
        name: "a_runner_join_still_needs_the_computer_linked_as_a_device",
        test: crate::join::a_runner_join_still_needs_the_computer_linked_as_a_device,
    },
];

#[test]
fn every_documented_status_is_exercised() {
    assert_shard_covered(COVERED, OpenApiShard::Sealed);
}
