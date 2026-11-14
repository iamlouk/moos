-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordTypeMergeRhsEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
