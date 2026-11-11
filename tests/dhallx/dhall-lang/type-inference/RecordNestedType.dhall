-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordNestedTypeA.dhall | FileCheck %s

-- CHECK: {{[{] a : [{] b : Type [}] [}]}}
