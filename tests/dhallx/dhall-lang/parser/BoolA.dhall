-- RUN: %dhall --parse %lang/tests/parser/success/unit/BoolA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
