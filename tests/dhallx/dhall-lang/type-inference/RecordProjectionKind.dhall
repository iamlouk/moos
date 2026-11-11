-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordProjectionKindA.dhall | FileCheck %s

-- CHECK: {{[{] x : Kind [}]}}
