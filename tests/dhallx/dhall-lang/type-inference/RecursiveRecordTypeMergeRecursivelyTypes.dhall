-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordTypeMergeRecursivelyTypesA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Kind}}
