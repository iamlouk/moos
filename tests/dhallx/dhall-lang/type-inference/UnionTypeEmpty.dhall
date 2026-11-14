-- RUN: %dhall --check %lang/tests/type-inference/success/unit/UnionTypeEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
