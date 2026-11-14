-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/List/null/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
