-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordTypeEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
