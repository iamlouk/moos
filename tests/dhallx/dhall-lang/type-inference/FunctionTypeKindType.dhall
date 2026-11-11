-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FunctionTypeKindTypeA.dhall | FileCheck %s

-- CHECK: {{Kind}}
