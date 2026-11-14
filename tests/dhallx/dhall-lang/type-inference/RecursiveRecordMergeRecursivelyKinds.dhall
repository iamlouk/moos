-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordMergeRecursivelyKindsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : [{] a : Kind, b : Kind [}] [}]}}
