-- RUN: %dhall --check %lang/tests/alpha-normalization/success/unit/FunctionTypeBindingXA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
