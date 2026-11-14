-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordOneValueA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : [{][}] [}]}}
