# README claims and the tests behind them

Read, not run. Each row is a README claim and the test that names it, by test name and file, or UNTESTED where no test name was found. Taken at `89f9377`; names were found by searching test names, so a claim marked UNTESTED may be covered by a test whose name does not say so.

| README claim | Test |
| --- | --- |
| `CreateService` takes a required `size`, rounded up to whole 4 KiB pages | `ws_handler.rs`: `service_file_size_rounds_up_to_whole_pages`, `create_service_sets_the_file_size_rounded_to_pages` |
| size at most the server maximum, default 10 MiB | `ws_handler.rs`: `service_file_size_refuses_zero_and_too_large`, `default_maximum_is_ten_mebibytes`, `create_service_refuses_sizes_above_the_maximum_and_accepts_the_maximum` |
| Local mapping: offered the file's path plus a per-connection nonce file | `ws_handler.rs`: `trusted_local_service_with_a_write_grant_is_offered_path_and_nonce`, `another_tenants_service_is_refused_and_writes_no_nonce` |
| Echoing the nonce proves the same filesystem | `ws_handler.rs`: `correct_nonce_is_acknowledged_and_the_nonce_file_is_deleted`, `wrong_nonce_is_denied_and_cannot_be_retried`, `a_nonce_for_one_file_cannot_confirm_another_file`; `tests/wss_loopback.rs`: `an_admin_opens_local_mapping_and_a_client_completes_the_handshake_over_real_wss` |
| Local clients write straight into the mapping and report the changed ranges | `lib.rs`: `writes_through_the_mapping_reach_the_file`; `ws_handler.rs`: `a_local_flush_reaches_local_receivers_as_ranges_and_remote_receivers_with_bytes` |
| Remote clients receive the file once (`Resync`) | `ws_handler.rs`: `resync_sends_the_whole_file_then_resync_done`, `a_file_over_one_frame_is_split_at_the_maximum_in_offset_order` |
| Every flush reaches remote clients as range frames carrying the bytes | `ws_handler.rs`: `a_local_flush_reaches_local_receivers_as_ranges_and_remote_receivers_with_bytes`, `a_remote_flush_writes_the_file_and_forwards_at_flush_end`, `adjacent_frames_of_one_flush_merge_into_one_range` |
| One sequence number per flush | `ws_handler.rs`: `each_flush_gets_the_next_sequence_number`, `refused_flushes_forward_nothing_and_do_not_spend_a_sequence_number` |
| Rotation, resize: drain barrier, requester fills the new file, commit or abort | `ws_handler.rs`: `resize_prepares_a_zeroed_file_for_the_requester_who_fills_it_then_commits`, `a_member_that_does_not_drain_is_dropped_with_a_loss_at_the_commit`, `only_one_rotation_runs_at_a_time_and_drain_acks_are_checked`; `rotation.rs`: `drain_tracking_requires_every_expected_session`; abort: UNTESTED by name (not searched beyond these names) |
| Rotation, revocation: the file moves; the revoked client is dropped | `ws_handler.rs`: `revocation_keeps_the_layout_tells_the_rest_and_drops_the_revoked_client`, `a_tenant_wide_revoke_moves_every_service_the_client_lost_and_only_those`, `a_revoked_members_mapping_of_the_old_file_sees_nothing_written_after_the_move` |
| Grants are per client, tenant and service; a tenant-wide grant is shorthand for every service | `grants.rs`: `a_tenant_wide_grant_is_shorthand_for_every_service`, `revoking_a_service_grant_removes_access_to_that_service_only`; `ws_handler.rs`: `a_tenant_wide_grant_reaches_every_service` |
| Checked on every request that names a service | partial: `ws_handler.rs`: `e_other_tenant_cannot_use_a_service_it_does_not_own`, `unknown_services_and_other_tenants_are_refused`, `another_tenants_file_is_refused_and_queues_nothing`; a per-request-type census: UNTESTED |
| `Grant`, `Revoke`, `ListGrants` administer grants | `ws_handler.rs`: `a_revoke_is_still_in_force_after_a_restart`, `a_revoke_that_cannot_be_recorded_is_refused_and_changes_nothing`; `grants.rs`: `list_names_tenant_admin_resize_and_tenant_wide_service_admin` (store level); `ListGrants` over the wire: UNTESTED by name |
| Revoking a client from a service rotates that service's file | `ws_handler.rs`: `a_revoked_client_that_only_held_a_path_still_loses_it`, `revocation_is_not_held_up_by_the_rotation_rate_limits` |
| The engine is `role-system` | UNTESTED (a statement about a dependency) |
| The protocol is not frozen until the first coordinated release | UNTESTED (a statement of intent) |
| Known limit: not a backup, checkpointing or failover system | UNTESTED (a statement of scope) |
| Known limit: one server only; clustering is experimental and compiled only with the `clustering` feature | `tests/clustering_comprehensive.rs` exists; the feature gate: UNTESTED by name |
| Known limit: no per-file operating-system permissions on service files | UNTESTED for service files; `private_dir.rs`: `unix_mode_lets_others_traverse_but_not_list` covers directories |
| Audit log is hash-chained; `verify_audit` detects modification | `persist.rs`: `an_untouched_audit_log_verifies_as_a_chain`, `an_edited_audit_line_is_found_at_its_sequence`, `an_edited_line_with_its_hash_recomputed_still_breaks_the_next_link` |
| `verify_audit` detects insertion and reordering | UNTESTED by name |
| A log cut at the front or tail verifies unless the head was recorded (`audit_head`) | `persist.rs`: `the_head_changes_with_every_event_and_shows_a_cut_tail`, `a_cut_tail_is_found_against_a_recorded_head`, `a_head_older_than_the_retained_events_is_reported_as_pruned_not_as_cut`; the "verifies unless recorded" half as its own test: UNTESTED by name |
| A failed audit write is counted in `audit_failures` and never blocks the operation | `ws_handler.rs`: `a_failing_audit_store_is_counted_and_does_not_block_grant_or_revoke` |
| A tenant administrator reads only its own tenant's events (`ReadAudit`); untagged and server-wide events are never served | `ws_handler.rs`: `untagged_events_are_returned_to_nobody`, `read_audit_needs_tenant_admin`, `read_audit_pages_clamps_and_refuses_what_it_should`; `persist.rs`: `tenant_reads_skip_untagged_and_other_tenants_events_and_page`, `a_retagged_v2_event_is_never_served_to_the_other_tenant` |
| Tag covered by the hash chain since `commy-audit-v2`; older events carry v1 | `persist.rs`: `new_audit_events_are_hashed_with_v2_and_verify`, `a_log_written_under_v1_keeps_verifying_and_may_continue_under_v2` |
| Grant log folded into a snapshot every 1000 changes (`COMMY_GRANT_COMPACT_AFTER`) | `tests/grant_compaction.rs`: `the_log_compacts_itself_at_the_threshold`, `a_compacted_log_answers_as_the_whole_log_does`; the default 1000 and the variable name: UNTESTED by name |
| `auth_methods` default `api_key,jwt`; `basic` and `mtls` opt-in | `config.rs`: `auth_methods_parse_known_names_and_refuse_unknown_ones`; `tests/mtls_loopback.rs`: `a_method_left_out_of_auth_methods_is_refused_even_with_a_good_certificate`; the default value: UNTESTED by name |
| `mtls` names `commy://<tenant>/<client_id>` | `tests/mtls_loopback.rs`: `a_certificate_naming_another_tenant_is_refused`; `framework_verifier.rs`: `mtls_is_rejected_without_a_certificate_for_another_tenant_and_for_an_unknown_one` |
| `custom` is never offered by the binary | `ws_handler.rs`: `basic_and_custom_credentials_are_refused_and_never_echoed`; `framework_verifier.rs`: `custom_credentials_are_unsupported` |

— lane: commy
