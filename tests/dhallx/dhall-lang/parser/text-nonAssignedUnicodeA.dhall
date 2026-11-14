-- RUN: %dhall --parse %lang/tests/parser/success/text/nonAssignedUnicodeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"🿰"}}
