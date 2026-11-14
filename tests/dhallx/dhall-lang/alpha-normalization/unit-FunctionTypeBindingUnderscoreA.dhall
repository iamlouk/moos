-- RUN: %dhall --check %lang/tests/alpha-normalization/success/unit/FunctionTypeBindingUnderscoreA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
