-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/List/any/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
