-- RUN: %dhall --parse %lang/tests/parser/success/unit/KindA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Kind}}
