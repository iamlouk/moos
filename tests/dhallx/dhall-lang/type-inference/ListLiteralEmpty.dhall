-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ListLiteralEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List Bool}}
