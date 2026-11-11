-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordTypeMixedKindsA.dhall | FileCheck %s

-- CHECK: {{Kind}}
