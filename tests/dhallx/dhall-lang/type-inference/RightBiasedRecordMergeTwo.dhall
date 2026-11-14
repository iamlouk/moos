-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RightBiasedRecordMergeTwoA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : [{][}] [}]}}
