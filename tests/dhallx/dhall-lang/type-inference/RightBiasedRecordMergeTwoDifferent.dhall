-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RightBiasedRecordMergeTwoDifferentA.dhall | FileCheck %s

-- CHECK: {{[{] x : Bool [}]}}
