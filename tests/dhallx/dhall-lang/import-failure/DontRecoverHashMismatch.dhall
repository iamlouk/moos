-- XFAIL: *
-- NOTE: no CBOR semantic hashing: import integrity checks are not implemented
-- RUN: not env -u DHALL_TEST_UNSET DHALL_TEST_VAR="6 * 7" HOME=%lang/tests/import/home %dhall --normalize %lang/tests/import/failure/unit/DontRecoverHashMismatch.dhall 2>&1 | FileCheck %s

-- CHECK: {{error}}
