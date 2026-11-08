-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordProjectionEmptyKindA.dhall | FileCheck %s

-- CHECK: {{[{][}]}}
