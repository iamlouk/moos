-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordNestedTypeLikeA.dhall | FileCheck %s

-- CHECK: {{[{] a : [{] b : Type [}] [}]}}
