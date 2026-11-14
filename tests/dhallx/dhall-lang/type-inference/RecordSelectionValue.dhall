-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordSelectionValueA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{][}]}}
