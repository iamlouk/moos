-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FunctionTypeTermTermA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
