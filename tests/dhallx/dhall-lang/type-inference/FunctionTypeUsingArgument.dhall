-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FunctionTypeUsingArgumentA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
