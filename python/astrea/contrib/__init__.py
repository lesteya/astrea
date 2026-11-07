"""Ready-made components for shops and content sites.

Import them like any component package::

    from astrea.contrib import Breadcrumbs, CsrfInput, FormField, Pagination, Picture, SeoHead, Toast, Toasts

- ``SeoHead`` — ``<title>``, description, canonical, Open Graph, hreflang, robots, JSON-LD;
- ``Breadcrumbs`` — navigation with schema.org ``BreadcrumbList``;
- ``Pagination`` — previous/next and page numbers with gaps;
- ``Picture`` — responsive ``<img>`` with ``srcset`` from a URL builder;
- ``Toasts`` / ``Toast`` — a notification container and out-of-band notifications;
- ``CsrfInput`` — hidden CSRF field (``ctx.csrf_token``) for forms without JavaScript;
- ``FormField`` — label, input and error of an :class:`astrea.forms.Field`.
"""
