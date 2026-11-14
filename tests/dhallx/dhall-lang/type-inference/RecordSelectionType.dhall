-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordSelectionTypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
