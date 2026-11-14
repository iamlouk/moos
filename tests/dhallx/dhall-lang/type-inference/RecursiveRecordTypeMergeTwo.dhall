-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordTypeMergeTwoA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
