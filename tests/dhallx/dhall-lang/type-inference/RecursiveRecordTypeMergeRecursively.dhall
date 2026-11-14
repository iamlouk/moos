-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordTypeMergeRecursivelyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
