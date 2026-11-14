-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ShowConstructorEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Text}}
