-- XFAIL: *
-- RUN: %dhall --check %lang/tests/alpha-normalization/success/unit/FunctionNestedBindingXXFreeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{.*}}
