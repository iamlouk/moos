-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordEmptyA.dhall | FileCheck %s

-- CHECK: {{[{][}]}}
