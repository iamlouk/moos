-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RightBiasedRecordMergeRhsEmptyA.dhall | FileCheck %s

-- CHECK: {{[{] x : [{][}] [}]}}
