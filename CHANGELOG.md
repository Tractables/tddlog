# Changelog

## Unreleased

- `GroundProgram::atoms` and `GroundProgram::rules` are methods that return
  slices, no longer public fields. A ground program keeps the structure it
  computed for its atoms and rules, and changes them only through methods
  that drop what they invalidate.

## 0.2.0

First release.
