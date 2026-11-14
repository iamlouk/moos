-- RUN: %dhall --parse %lang/tests/parser/success/unit/SomeXA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Some x}}
