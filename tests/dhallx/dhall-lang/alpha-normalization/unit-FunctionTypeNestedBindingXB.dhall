-- RUN: %dhall --check %lang/tests/alpha-normalization/success/unit/FunctionTypeNestedBindingXB.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
