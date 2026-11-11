-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordOneKindA.dhall | FileCheck %s

-- CHECK: {{[{] x : Kind [}]}}
