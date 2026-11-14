-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordTypeMergeRecursivelyKindsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Sort}}
