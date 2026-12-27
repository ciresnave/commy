# TLS and client-certificate claims, and the tests that name them

Read at `e742421`, not run. Each row is a sentence of `docs/AUTHENTICATION.md` (A) or `docs/DEPLOYMENT.md` (D) and the test that
would fail if it were false, or UNTESTED. Paths: T `src/server/tls.rs`, O `src/server/ocsp.rs`, M `src/server/mtls.rs`,
FV `src/server/framework_verifier.rs`, C `src/config.rs`, L `tests/mtls_loopback.rs`, OI `tests/mtls_ocsp.rs`.

How it was made: a read-only agent proposed the rows from the code; I checked by grep that 24 of the test names it cites exist at
`e742421` (the first 24 I picked, not all), and read the test at O:967 against row 52. Line numbers and what each test asserts are the
agent's reading, not re-checked row by row. **No hand break was run for these rows**; the breaks run for `tls.rs` are in
`TLS-SESSION-MUTATION-RECORD.md` (a different branch). PARTIAL means the test covers part of the claim.

| # | claim | doc | test | gap |
|---|---|---|---|---|
| 1 | `tls_client_auth` accepts off (default), optional, required | A:73 | `client_auth_parses_three_words` C:554 | PARTIAL: default off not asserted |
| 2 | `required`: a client without a valid certificate cannot connect | A:74 | `required_refuses_a_client_with_no_certificate` T:550; `required_refuses_a_client_without_a_certificate_and_one_from_another_ca` L:200 |  |
| 3 | `optional`: a client without a certificate connects and uses another method | A:74 | `optional_accepts_a_client_with_no_certificate` T:565; `optional_lets_a_client_without_a_certificate_connect_but_not_use_mtls` L:192 | PARTIAL: login by another method not tested |
| 4 | `optional`: a presented invalid certificate fails the handshake | A:75 | `a_certificate_from_another_ca_is_refused_in_both_modes` T:556 | PARTIAL: only an untrusted CA |
| 5 | rustls checks the chain in the handshake | A:73 | `a_certificate_from_the_trusted_ca_is_accepted_and_seen_by_the_server` T:542 | behaviour, not the verifier type |
| 6 | a certificate names one identity by one SAN URI `commy://<tenant>/<client>` | A:78 | `a_commy_uri_names_the_tenant_and_the_client` M:244 |  |
| 7 | tenant charset and 1 to 64 | A:78 | `malformed_commy_uris_are_refused` M:271 | PARTIAL: no 64/65 boundary |
| 8 | client id charset and 1 to 128 | A:79 | `malformed_commy_uris_are_refused` M:271 | PARTIAL: 128 not a literal |
| 9 | client id is one path segment | A:80 | `malformed_commy_uris_are_refused` M:271 |  |
| 10 | subject, CN and other SANs are ignored | A:80 | `other_san_names_are_never_the_identity` M:252 | PARTIAL: CN never set |
| 11 | no such URI names nothing | A:81 | `other_san_names_are_never_the_identity` M:252; `a_certificate_that_names_no_commy_identity_is_refused` L:183 |  |
| 12 | two commy URIs name nothing | A:81 | `two_commy_uris_are_refused_not_picked` M:263 |  |
| 13 | a malformed commy URI names nothing | A:81 | `malformed_commy_uris_are_refused` M:271; `garbage_is_malformed` M:292 |  |
| 14 | `Authenticate` with method mtls; identity is the client_id | A:81 | `a_certificate_naming_the_tenant_authenticates_as_its_client_id` L:164 |  |
| 15 | accepted only when the certificate names that tenant | A:82 | `a_certificate_naming_another_tenant_is_refused` L:174; `mtls_is_rejected_without_a_certificate_for_another_tenant_and_for_an_unknown_one` FV:580 |  |
| 16 | ...and the tenant has a database | A:82 | FV:580 (same) | PARTIAL: verifier level only |
| 17 | a certificate carries no tenant-level scope | A:83 | `a_certificate_naming_this_tenant_is_that_identity_with_no_tenant_scopes` FV:572 |  |
| 18 | mtls is opt-in via `auth_methods` | A:58 | `a_method_left_out_of_auth_methods_is_refused_even_with_a_good_certificate` L:220; `auth_methods_parse_known_names_and_refuse_unknown_ones` C:544 |  |
| 19 | SDK `auth::mtls()` sends method mtls | A:86 | UNTESTED here | SDK crate |
| 20 | SDK `with_tls_client_identity` / `with_tls_root_pem` | A:86 | UNTESTED here | SDK crate |
| 21 | SDK refuses `auth::mtls()` without an identity | A:99 | UNTESTED here | SDK crate |
| 22 | a certificate in its issuer's CRL fails the handshake | A:101 | `a_revoked_certificate_is_refused_and_a_valid_one_still_accepted` T:571; control `without_a_crl_the_same_certificate_is_accepted` T:717 |  |
| 23 | with a CRL configured, a certificate whose issuer has none in the file is refused | A:102 | UNTESTED | every CRL test has one CA |
| 24 | CRL file read at start-up; missing, empty or unparsable stops start-up | A:103 | `a_missing_empty_or_garbled_crl_file_is_refused` T:725 | PARTIAL: constructor, not the binary |
| 25 | a CRL path without `tls_client_auth` stops start-up | A:104 | UNTESTED | check at mod.rs:143 |
| 26 | valid PEM holding no CRL is refused | A:108 | `a_missing_empty_or_garbled_crl_file_is_refused` T:725; `a_replacement_file_that_cannot_be_used_changes_nothing` T:683 | PARTIAL: PEM of other items not tested |
| 27 | reload checks mtime and length every N seconds | A:105 | `a_certificate_revoked_while_the_server_runs_is_refused_on_the_next_handshake` T:636 | PARTIAL: `poll()` by hand; timer not run |
| 28 | a changed valid file replaces the list for new connections | A:106 | T:636 (same) |  |
| 29 | open connections are not touched | A:107 | `a_connection_open_before_the_reload_keeps_working_after_it` T:650 |  |
| 30 | a changed unusable file leaves the list in force | A:107 | `a_replacement_file_that_cannot_be_used_changes_nothing` T:683 |  |
| 31 | ...and is logged and audited as "client CRL reload rejected" | A:108 | UNTESTED | text built in mod.rs:219 |
| 32 | a list past nextUpdate is still used and reported once | A:109 | `a_list_past_its_next_update_is_reloaded_and_reported_stale` T:708 | PARTIAL: "still used", "once" not asserted |
| 33 | reload default 0 reads once | A:109 | UNTESTED |  |
| 34 | OCSP is off by default | A:110 | UNTESTED |  |
| 35 | OCSP applies to mtls logins only, before the login is accepted | A:110 | `a_certificate_the_responder_calls_revoked_is_refused_at_authenticate` OI:304; `a_certificate_the_responder_calls_good_authenticates` OI:295 | PARTIAL: "other methods pay nothing" untested |
| 36 | OCSP needs `tls_client_auth`, CA path and hosts | A:110 | UNTESTED | refusals at main.rs:82 |
| 37 | the certificate's AIA names the responder | A:110 | `a_certificate_that_names_no_responder_is_refused_or_let_through_by_the_failure_mode` O:1141 |  |
| 38 | an empty hosts list is a start-up error | A:113 | `an_empty_host_list_is_an_error_not_permission` O:928 | PARTIAL: settings constructor only |
| 39 | only http/https addresses whose host is on the list are queried | A:113 | `only_http_and_https_urls_without_credentials_are_queried` O:916; `a_responder_host_that_is_not_on_the_list_is_never_contacted` O:863 |  |
| 40 | host match ignores port and case; list comma separated | A:140 | O:916 (same) | PARTIAL: comma/space trimming untested |
| 41 | loopback, private and link-local addresses refused | A:113 | `a_loopback_responder_is_refused_even_when_it_is_on_the_list` O:887; `a_name_that_resolves_to_a_private_address_is_refused` O:899 | PARTIAL: 10.x/192.168.x/169.254.x not tested |
| 42 | `allow_private` drops only the address guard, logged at start-up | A:113 | `allowing_private_addresses_never_bypasses_the_host_list` O:871 | PARTIAL: log line untested |
| 43 | redirects are not followed | A:113 | `a_redirect_is_not_followed` O:933 |  |
| 44 | one total time limit, default 5 s | A:113 | `a_responder_that_does_not_answer_is_cut_off_at_the_timeout` O:854 | PARTIAL: default 5 not asserted |
| 45 | answer read to at most 64 KiB | A:113 | `a_response_over_the_size_cap_is_refused` O:944 | PARTIAL: boundary not tested |
| 46 | concurrent logins with one certificate share one query | A:113 | `ten_logins_with_one_certificate_make_one_query` O:951 |  |
| 47 | answer accepted only if signed by the issuing CA or its OCSP-signing delegate | A:114 | `a_signed_good_response_from_the_issuer_is_believed` O:568; `a_response_signed_by_a_delegated_responder_is_believed` O:584; `a_forged_signature_is_refused` O:595; `a_response_signed_by_a_certificate_the_issuer_did_not_delegate_is_refused` O:626; `an_openssl_response_with_one_changed_byte_is_refused` O:1199 |  |
| 48 | ...names the certificate asked about | A:114 | `a_response_for_another_serial_is_refused` O:603 |  |
| 49 | ...within thisUpdate and nextUpdate | A:114 | `an_expired_response_is_refused` O:612; `a_response_dated_in_the_future_is_refused` O:619; `the_date_limits_of_a_response_are_exact` O:1051 | PARTIAL: doc omits the clock-skew allowance |
| 50 | only `good` lets the login through | A:114 | `a_good_answer_lets_the_login_through_and_is_remembered` O:813; `a_revoked_answer_refuses_the_login` O:823 |  |
| 51 | request uses SHA-256; an answer with another hash is "status not established" | A:115 | `an_answer_that_names_the_certificate_with_another_hash_is_not_good` O:970 | PARTIAL: `hard` refusal not run end to end |
| 52 | "OpenSSL's responder echoes the request" | A:115 | run by hand, not a test: OpenSSL 3.5.7 `openssl ocsp`, a CA and a leaf as in the doc: a default request names the certificate with sha1 and the responder's answer names it with sha1; with `-sha256` the request and the answer both say sha256 (both `Cert Status: good`, `Response verify OK`) | the doc sentence is true; the test comment at O:967 is also true (OpenSSL's own request defaults to SHA-1). Not a contradiction; not an automated test |
| 53 | unestablishable status: `hard` (default) refuses | A:116 | `an_unreachable_responder_refuses_the_login_unless_soft_failure_is_chosen` OI:321; `an_unknown_answer_refuses_unless_soft_fail_is_chosen` O:838 | PARTIAL: default hard not asserted |
| 54 | `soft` lets it through with a warning in the log and audit trail | A:116 | OI:321; O:838 | PARTIAL: warning text never read |
| 55 | good/revoked answers cached at most `cache_secs` (default 3600) | A:117 | `an_answer_is_not_kept_longer_than_the_cache_time` O:983; `an_answer_is_not_served_at_the_instant_its_cache_time_ends` O:999 | PARTIAL: default 3600 not asserted |
| 56 | ...and never past nextUpdate | A:117 | `an_answer_is_not_kept_past_its_own_next_update` O:1017 |  |
| 57 | cache is per certificate; time starts when received | A:139 | `two_certificates_are_both_kept_in_the_cache` O:1096 | PARTIAL: issuer not varied |
| 58 | no nextUpdate: accepted one hour after thisUpdate | A:139 | `an_undated_good_answer_is_asked_again_once_its_age_limit_passes` O:1246 |  |
| 59 | an issuer-signed answer needs no OCSP-signing usage; a separate responder does | A:139 | O:568; O:626 |  |
| 60 | client sees only "Authentication failed"; reason in the audit trail | A:141 | OI:304 | PARTIAL: unreachable-under-hard text not asserted |
| 61 | audit line form `authentication REFUSED tenant=.. method=mtls (certificate status: ..)` | A:144 | OI:304 | revoked case only |
| 62 | server prints each audit line to stderr as `[audit] <line>` | A:144 | UNTESTED |  |
| 63 | audit stored one JSON file per event | A:144 | `the_binary_prints_the_ready_line_and_the_address_clients_connect_to` tests/startup_lines.rs:9 | PARTIAL: hash/prev/ts_ms/schema not asserted |
| 64 | a tenant administrator can read events with `ReadAudit` | A:144 | not searched | outside this census |
| 65 | two ready lines on stdout | A:142 | tests/startup_lines.rs:9 |  |
| 66 | server won't start without TLS, with the stated text | A:143 | UNTESTED | text at main.rs:226 |
| 67 | `tls_client_ca_path` may equal the server CA | A:143 | UNTESTED |  |
| 68 | the server does not contact the responder at start-up | A:143 | UNTESTED |  |
| 69 | `auth_methods = "mtls"` with `required` is a valid pair | A:143 | `the_new_keys_are_accepted_in_the_file` C:563; L:70 |  |
| 70 | mtls in `auth_methods` with `tls_client_auth` off stops start-up | A:59 | UNTESTED | binary only, main.rs:70 |
| 71 | a refused login: TLS accepted, the failure is in the reply | A:144 | OI:304 |  |
| 72 | paths in commy.toml read relative to the start directory | A:145 | UNTESTED |  |
| 73 | key may be PKCS#8, PKCS#1 or SEC1 | A:145 | UNTESTED | only PKCS#8 keys are written by tests |
| 74 | the server certificate must name the host in the client's URL | A:145 | UNTESTED here | SDK checks it |
| 75 | login needs no registered user; the tenant needs its database | A:147 | FV:572; L:164 | PARTIAL |
| 76 | `COMMY_TLS_CERT_PATH` / `_KEY_PATH` are both needed for WSS | D:21 | `a_certificate_file_with_no_certificate_is_refused` T:406; `a_key_file_with_no_key_is_refused` T:417; `a_certificate_that_does_not_match_the_key_is_refused` T:441 | PARTIAL: "both needed" is a code path |
| 77 | production start refuses without certificate and key | D:67 | UNTESTED | same as 66 |
| 78 | restart-only keys; the file is re-read every 5 s for live keys | D:13 | `the_watcher_applies_a_changed_file_rejects_a_bad_one_and_notes_restart_keys` C:501 | PARTIAL: 5 s not checked |
| 79 | the docs' OCSP settings block loads with its values | A:121 | `the_ocsp_settings_block_in_the_docs_loads_with_the_values_it_shows` C:387 | PARTIAL: four values only |
| 80 | an unknown key stops start-up; secrets are refused in the file | D:11 | `a_misspelt_or_unknown_key_is_an_error_not_ignored` C:328; `secrets_and_the_dev_auth_switch_are_refused_in_a_file` C:333 |  |

## Counts

80 rows. UNTESTED: 19-21 and 74 (SDK crate), 23, 25, 31, 33, 34, 36, 52, 62, 66, 67, 68, 70, 72, 73, 77 (15 server-side, 4 SDK, 19 in all). 30 PARTIAL: 1, 3, 4, 7, 8,
10, 16, 24, 26, 27, 32, 35, 38, 40, 41, 42, 44, 45, 49, 51, 53, 54, 55, 57, 60, 63, 75, 76, 78, 79. Row 64 (`ReadAudit`) was not searched.

## Gaps by kind

- **Start-up refusals** (nothing runs the binary or `initialize_tls` on a bad setting): 25, 36, 66, 70, 77.
- **Handshake behaviour:** 23 (issuer with no CRL in the file), 3 and 4 (the `optional` mode), 67, 73 (PKCS#1 and SEC1 keys).
- **Login and OCSP behaviour:** 35 (other methods pay nothing), 68.
- **Defaults not asserted:** 1, 33, 34, 44, 53, 55.
- **Audit and log text:** 31, 54, 62, 63.
- **Boundaries:** 7, 8, 45, 41.
- **Row 52 settled by a run:** OpenSSL 3.5.7 answers with the hash the request used (sha1 request: sha1 answer; `-sha256` request: sha256 answer), so `AUTHENTICATION.md:115` is right, and so is the comment at `ocsp.rs:967` (the OpenSSL client's own request defaults to SHA-1). Commy's request is SHA-256, and the OpenSSL responder answers in kind. No text changed.
