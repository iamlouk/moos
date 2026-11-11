-- RUN: env -u DHALL_TEST_UNSET DHALL_TEST_VAR=42 HOME=%lang/tests/import/home %dhall --normalize %lang/tests/import/success/unit/QuotedPathA.dhall | FileCheck %s

-- CHECK: {{"Hello, world!}}
-- CHECK-NEXT: {{"}}
