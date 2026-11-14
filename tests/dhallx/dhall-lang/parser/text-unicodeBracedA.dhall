-- RUN: %dhall --parse %lang/tests/parser/success/text/unicodeBracedA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"Āက𐀀􀀀"}}
