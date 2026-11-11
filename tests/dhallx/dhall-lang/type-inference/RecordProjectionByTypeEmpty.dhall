-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordProjectionByTypeEmptyA.dhall | FileCheck %s

-- CHECK: {{[{][}]}}
