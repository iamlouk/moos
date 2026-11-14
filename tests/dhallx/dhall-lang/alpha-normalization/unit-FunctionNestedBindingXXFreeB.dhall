-- XFAIL: *
-- RUN: %dhall --check %lang/tests/alpha-normalization/success/unit/FunctionNestedBindingXXFreeB.dhall | FileCheck --match-full-lines %s

-- CHECK: {{.*}}
