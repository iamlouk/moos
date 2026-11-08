-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordMergeBoolTypeA.dhall | FileCheck %s

-- CHECK: {{Kind}}
