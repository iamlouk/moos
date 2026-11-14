-- RUN: %dhall --check %lang/tests/type-inference/success/regression/RecursiveRecordTypeMergeTripleCollisionA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
