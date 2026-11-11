-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RightBiasedRecordMergeTwoA.dhall | FileCheck %s

-- CHECK: {{[{] x : [{][}] [}]}}
