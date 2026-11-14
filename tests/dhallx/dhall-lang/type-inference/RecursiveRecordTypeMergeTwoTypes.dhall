-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordTypeMergeTwoTypesA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Kind}}
