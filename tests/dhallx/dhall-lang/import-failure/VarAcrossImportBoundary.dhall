-- RUN: not env -u DHALL_TEST_UNSET DHALL_TEST_VAR="6 * 7" HOME=%lang/tests/import/home %dhall --normalize %lang/tests/import/failure/unit/VarAcrossImportBoundary.dhall 2>&1 | FileCheck %s

-- CHECK: {{error}}
