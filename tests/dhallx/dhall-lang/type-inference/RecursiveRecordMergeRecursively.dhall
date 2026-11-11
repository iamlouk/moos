-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordMergeRecursivelyA.dhall | FileCheck %s

-- CHECK: {{[{] x : [{] a : Bool, b : Bool [}] [}]}}
