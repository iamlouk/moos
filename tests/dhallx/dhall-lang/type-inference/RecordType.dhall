-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordTypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
