-- RUN: %dhall --check %lang/tests/alpha-normalization/success/unit/FunctionTypeBindingXB.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
