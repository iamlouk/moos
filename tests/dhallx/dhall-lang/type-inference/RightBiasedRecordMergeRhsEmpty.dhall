-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RightBiasedRecordMergeRhsEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : [{][}] [}]}}
