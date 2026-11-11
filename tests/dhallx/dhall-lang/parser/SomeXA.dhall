-- RUN: %dhall --parse %lang/tests/parser/success/unit/SomeXA.dhall | FileCheck %s

-- CHECK: {{Some x}}
