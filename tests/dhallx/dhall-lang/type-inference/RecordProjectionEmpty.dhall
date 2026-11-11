-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordProjectionEmptyA.dhall | FileCheck %s

-- CHECK: {{[{][}]}}
