-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordMergeBoolTypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Kind}}
