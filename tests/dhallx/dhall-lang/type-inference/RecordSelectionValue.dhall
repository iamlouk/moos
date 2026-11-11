-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordSelectionValueA.dhall | FileCheck %s

-- CHECK: {{[{][}]}}
