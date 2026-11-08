-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordNestedKindA.dhall | FileCheck %s

-- CHECK: {{[{] a : [{] b : Kind [}] [}]}}
