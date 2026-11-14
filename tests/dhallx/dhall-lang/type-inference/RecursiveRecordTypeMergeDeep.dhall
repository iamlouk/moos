-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordTypeMergeDeepA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
