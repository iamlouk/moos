-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ShowConstructorNonEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Text}}
