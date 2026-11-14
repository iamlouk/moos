-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordSelectionKindA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Kind}}
