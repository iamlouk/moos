-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FunctionTypeKindTypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Kind}}
