-- RUN: %dhall --check %lang/tests/alpha-normalization/success/unit/FunctionTypeNestedBindingXA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
