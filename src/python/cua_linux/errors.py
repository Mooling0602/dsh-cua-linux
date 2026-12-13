"""Errors that cross the JSONL protocol or the transport boundary."""


class Refusal(Exception):
    def __init__(self, code, message):
        self.code = code
        super().__init__(message)


class BusLost(Exception):
    """Transport failure, not an unreadable node in an otherwise live tree."""
