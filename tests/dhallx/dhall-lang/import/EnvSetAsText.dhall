-- XFAIL: *
-- RUN: env -u DHALL_TEST_UNSET DHALL_TEST_VAR=42 HOME=%lang/tests/import/home %dhall --normalize %lang/tests/import/success/unit/EnvSetAsTextA.dhall | FileCheck %s

-- CHECK: {{"6 \* 7"}}
