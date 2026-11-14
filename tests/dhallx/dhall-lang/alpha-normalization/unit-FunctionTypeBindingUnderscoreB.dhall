-- RUN: %dhall --check %lang/tests/alpha-normalization/success/unit/FunctionTypeBindingUnderscoreB.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
