-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordOneValueA.dhall | FileCheck %s

-- CHECK: {{[{] x : [{][}] [}]}}
