-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordSelectionKindA.dhall | FileCheck %s

-- CHECK: {{Kind}}
