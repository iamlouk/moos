-- RUN: env -u DHALL_TEST_UNSET DHALL_TEST_VAR="6 * 7" HOME=%lang/tests/import/home %dhall --normalize %lang/tests/import/success/unit/AlternativeWithWrongVariable1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Natural -> x}}
