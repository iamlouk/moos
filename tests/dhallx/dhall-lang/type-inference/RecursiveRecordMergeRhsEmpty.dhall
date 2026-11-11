-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordMergeRhsEmptyA.dhall | FileCheck %s

-- CHECK: {{[{] x : Bool [}]}}
