-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RightBiasedRecordMergeMixedKindsA.dhall | FileCheck %s

-- CHECK: {{[{] x : Type [}]}}
