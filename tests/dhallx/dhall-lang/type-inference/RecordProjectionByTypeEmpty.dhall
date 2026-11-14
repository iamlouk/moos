-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordProjectionByTypeEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{][}]}}
