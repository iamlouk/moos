-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RightBiasedRecordMergeTwoKindsA.dhall | FileCheck %s

-- CHECK: {{[{] x : Kind [}]}}
