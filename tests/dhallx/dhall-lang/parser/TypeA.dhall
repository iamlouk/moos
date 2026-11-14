-- RUN: %dhall --parse %lang/tests/parser/success/unit/TypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
