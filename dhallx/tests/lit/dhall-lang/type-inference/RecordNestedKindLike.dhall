-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordNestedKindLikeA.dhall | FileCheck %s

-- CHECK: {{[{] a : [{] b : Kind [}] [}]}}
