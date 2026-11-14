-- RUN: %dhall --parse %lang/tests/parser/success/text/nonAssignedUnicodeA.dhall | FileCheck %s

-- CHECK: {{"🿰"}}
