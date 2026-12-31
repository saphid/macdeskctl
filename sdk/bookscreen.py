"""Compatibility import for the former Bookscreen SDK."""
if __package__:
    from .macdeskctl import Mac
else:
    from macdeskctl import Mac

__all__ = ["Mac"]
