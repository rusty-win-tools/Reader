using System.Text;
using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.ApplicationModel.DataTransfer;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly TextBox search = new() { PlaceholderText = "Search events and reports" };
    private readonly CheckBox savedOnly = new() { Content = "Saved only" };
    private readonly ListView events = new() { IsItemClickEnabled = true };
    private readonly TextBlock eventCount = Caption("Opening library…");
    private readonly TextBlock headline = Heading("Opening library…");
    private readonly TextBlock metadata = Hint("");
    private readonly TextBlock comparison = Hint("");
    private readonly ComboBox reports = new() { HorizontalAlignment = HorizontalAlignment.Stretch, MinWidth = 0 };
    private readonly ComboBox view = new() { MinWidth = 0, HorizontalAlignment = HorizontalAlignment.Stretch };
    private readonly StackPanel reportHeader = new() { Spacing = 7, Visibility = Visibility.Collapsed };
    private readonly StackPanel passages = new() { Spacing = 16, MaxWidth = 860, Padding = new Thickness(0, 3, 12, 10) };
    private readonly ScrollViewer articleView = new();
    private readonly TextBox publisher = new() { Header = "Publisher", MaxLength = 100, PlaceholderText = "Source name" };
    private readonly TextBox reportTitle = new() { Header = "Headline (optional)", MaxLength = 200 };
    private readonly TextBox published = new() { Header = "Date (optional)", PlaceholderText = "YYYY-MM-DD", MaxLength = 60 };
    private readonly TextBox paste = new()
    {
        Header = "Report text", AcceptsReturn = true, PlaceholderText = "Paste a report to compare it with earlier coverage…",
        TextWrapping = TextWrapping.Wrap, VerticalAlignment = VerticalAlignment.Stretch,
        VerticalContentAlignment = VerticalAlignment.Top, Padding = new Thickness(12), FontSize = 16
    };
    private readonly TextBox destinationFilter = new() { Header = "Find a destination", PlaceholderText = "Event name, number or latest source" };
    private readonly ComboBox destination = new() { HorizontalAlignment = HorizontalAlignment.Stretch };
    private readonly List<(ulong Id, string Description)> destinations = [];
    private readonly Button moveReport = new() { Content = "Move report" };
    private readonly Button mergeEvents = new() { Content = "Merge events" };
    private readonly Button separateReport = new() { Content = "Separate report" };
    private readonly TextBlock groupName = Heading("");
    private readonly TextBlock placement = Paragraph("");
    private readonly TextBlock provenance = Paragraph("");
    private readonly StackPanel manage = new() { Spacing = 12, Visibility = Visibility.Collapsed };
    private readonly Border organizeEmpty = RustyUi.Empty("\uE8F1", "Choose an event first",
        "Select a report in the reading list to review its placement, edit the source or move it to another event.");
    private readonly DispatcherTimer debounce = new() { Interval = TimeSpan.FromMilliseconds(280) };
    private readonly ProgressBar loading = new() { IsIndeterminate = true, Visibility = Visibility.Collapsed };
    private readonly Button favorite = new() { Content = "Save event", IsEnabled = false };
    private readonly Button organize = new() { Content = "Organize", IsEnabled = false };
    private readonly TextBox feedAddress = new()
    {
        Header = "Public RSS or Atom address", PlaceholderText = "https://publisher.example/feed.xml", MaxLength = 2048
    };
    private readonly ListView feeds = new();
    private readonly TextBlock feedInfo = Hint("");
    private readonly Panel feedActions = RustyUi.Toolbar();
    private readonly ProgressBar downloading = new() { IsIndeterminate = true, Visibility = Visibility.Collapsed };
    private JsonElement selected;
    private bool busy, binding;
    private int pendingPage = -1;
    private bool HasReport => selected.ValueKind == JsonValueKind.Object;
    private ulong? EventId => HasReport ? selected.GetProperty("event").GetUInt64() : null;
    private ulong? ReportId => HasReport ? selected.GetProperty("id").GetUInt64() : null;
    private bool Draft => new[] { publisher, reportTitle, published, paste }.Any(box => box.Text.Length > 0);

    private static TextBlock Paragraph(string text) => new()
    {
        Text = text, FontSize = 16, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true, LineHeight = 24
    };

    private static Grid Layout(int fill, params FrameworkElement[] items)
    {
        var grid = new Grid { RowSpacing = 9 };
        for (int i = 0; i < items.Length; i++)
        {
            grid.RowDefinitions.Add(new RowDefinition { Height = i == fill ? new GridLength(1, GridUnitType.Star) : GridLength.Auto });
            Grid.SetRow(items[i], i);
            grid.Children.Add(items[i]);
        }
        return grid;
    }

    private static TextBlock Hint(string text)
    {
        var hint = Caption(text);
        hint.TextWrapping = TextWrapping.Wrap;
        hint.TextTrimming = TextTrimming.None;
        return hint;
    }

    private static Border ReadingHint(string glyph, string label, string description)
    {
        var hint = RustyUi.Empty(glyph, label, description);
        hint.Style = StyleFor("Inset");
        return hint;
    }

    private Button Command(string name, Func<Task> run, bool primary = false) => ActionButton(name, () => RunAsync(run), primary);

    private void BuildPages()
    {
        ReceivePathsAsync = ReviewFilesAsync;
        Root.AllowDrop = true;
        Root.DragOver += (_, e) =>
        {
            if (!e.DataView.Contains(StandardDataFormats.StorageItems)) return;
            e.Handled = true;
            e.AcceptedOperation = busy || hostDialog || hostCheckingClose ? DataPackageOperation.None : DataPackageOperation.Copy;
            e.DragUIOverride.Caption = "Review reports without subscribing";
        };
        Root.Drop += async (_, e) =>
        {
            if (!e.DataView.Contains(StandardDataFormats.StorageItems)) return;
            e.Handled = true;
            if (busy || hostDialog || hostCheckingClose) return;
            var deferral = e.GetDeferral();
            string[]? paths = null;
            try { await GuardAsync(async () => paths = (await e.DataView.GetStorageItemsAsync()).Select(f => f.Path).ToArray()); }
            finally { deferral.Complete(); }
            if (paths != null) await GuardAsync(() => ReviewFilesAsync(paths));
        };
        AutomationProperties.SetName(events, "Events, latest first");
        AutomationProperties.SetName(search, "Search reports, sources and headlines");
        AutomationProperties.SetName(reports, "Reports from oldest to newest");
        AutomationProperties.SetName(view, "Comparison filter");
        AutomationProperties.SetName(destination, "Choose a destination event");
        AutomationProperties.SetName(articleView, "Report passages and comparisons");
        ToolTipService.SetToolTip(favorite, "Save or unsave this event (Ctrl+D)");
        events.ItemContainerStyle = feeds.ItemContainerStyle = StyleFor("ResultItem");
        ScrollViewer.SetVerticalScrollBarVisibility(paste, ScrollBarVisibility.Auto);
        foreach (var option in new[] { "All passages", "New", "Repeated", "Changes", "Full report" }) view.Items.Add(option);
        view.SelectedIndex = 0;
        headline.TextWrapping = TextWrapping.Wrap;
        headline.MaxLines = 2;
        headline.TextTrimming = TextTrimming.CharacterEllipsis;
        headline.FontSize = 18;
        articleView.Content = passages;
        eventCount.TextAlignment = TextAlignment.Right;
        eventCount.VerticalAlignment = VerticalAlignment.Center;
        var library = Card(Layout(2, search, RustyUi.Cells((savedOnly, 1.25), (eventCount, 1)), events));
        library.Padding = new Thickness(12);
        var more = new MenuFlyout();
        void ReportAction(string label, Func<Task> action)
        {
            var item = new MenuFlyoutItem { Text = label };
            item.Click += async (_, _) => await GuardAsync(() => RunAsync(action));
            more.Items.Add(item);
        }
        ReportAction("Copy citation…", () => ShareAsync(false));
        ReportAction("Export report with citation…", () => ShareAsync(true));
        more.Items.Add(new MenuFlyoutSeparator());
        ReportAction("Undo or redo library change…", PreviousAsync);
        ReportAction("Library details and recovery…", LibraryAsync);
        olderReport.Click += async (_, _) => await GuardAsync(() => RunAsync(() => StepAsync(-1)));
        newerReport.Click += async (_, _) => await GuardAsync(() => RunAsync(() => StepAsync(1)));
        organize.Click += (_, _) => GoTo(2);
        reportHeader.Children.Add(headline);
        reportHeader.Children.Add(metadata);
        reportHeader.Children.Add(RustyUi.Pair(Row(olderReport, reports, newerReport), view, 420, 2.2));
        reportHeader.Children.Add(comparison);
        var actions = RustyUi.Toolbar(favorite, organize, new Button { Content = "More", Flyout = more });
        var detail = Card(Layout(1, reportHeader, articleView, actions));
        const double split = 680;
        var readingPage = new ScrollViewer { Content = RustyUi.Pair(library, detail, split, .52) };
        readingPage.SizeChanged += (_, e) =>
        {
            detail.Height = Math.Max(436, e.NewSize.Height);
            library.Height = e.NewSize.Width < split ? 250 : detail.Height;
        };
        loading.VerticalAlignment = VerticalAlignment.Top;
        loading.IsHitTestVisible = false;
        AddPage("Reading list", "\uE8F1", new Grid { Children = { readingPage, loading } },
            () => ShowPageAsync(() => RefreshAsync(EventId, ReportId)),
            RustyUi.Toolbar(ActionButton("Paste report", () => { GoTo(1); return Task.CompletedTask; }), Command("Import files", () => ReviewAsync(false), true)));
        var draftSize = Hint("0 / 192 KiB");
        draftSize.VerticalAlignment = VerticalAlignment.Center;
        paste.TextChanged += (_, _) =>
        {
            int bytes = Encoding.UTF8.GetByteCount(paste.Text.Trim().Replace("\r\n", "\n"));
            draftSize.Text = bytes > 192 * 1024 ? "Over the 192 KiB limit" : $"{bytes / 1024.0:N1} / 192 KiB";
        };
        var fields = RustyUi.Pair(RustyUi.Cells((publisher, 1), (reportTitle, 1.5)), published, 590, 2.6);
        var draft = Layout(2, fields, Hint("Enter a date, a timestamp with a time zone, or leave blank for import time."), paste,
            Row(draftSize, new Grid(), Command("Clear draft", ClearDraftAsync)),
            Hint("Import local RSS, Atom, XML, text, Markdown or saved HTML files. Reader keeps a copy and never changes the originals."));
        AddPage("Add reports", "\uE8A5", draft, commands: RustyUi.Toolbar(
            Command("Import files", () => ReviewAsync(false)), Command("Review pasted text", () => ReviewAsync(true), true)));

        groupName.TextWrapping = TextWrapping.Wrap;
        var context = Card(new StackPanel { Spacing = 10, Children =
        {
            groupName, provenance, RustyUi.Toolbar(Command("Rename event", () => LabelAsync(false)), Command("Edit source", () => LabelAsync(true))),
            RustyUi.Inset(new StackPanel { Spacing = 6, Children = { Caption("Why this report is here"), placement } }),
            Hint("Reader compares headlines and opening words within seven days when both dates are known. Imports do not regroup existing reports.")
        } });
        var move = Card(new StackPanel { Spacing = 10, Children =
        {
            Heading("Move or merge"), destinationFilter, destination,
            Hint("Move just this report or merge every report in the current event into the destination."),
            RustyUi.Toolbar(moveReport, mergeEvents)
        } });
        var separate = Card(new StackPanel { Spacing = 10, Children =
        {
            Heading("This report only"),
            Hint("Start a separate event or remove Reader’s copy. Removing the last report also removes its event."),
            RustyUi.Toolbar(separateReport, Command("Remove report", () => OrganizeAsync("remove")))
        } });
        manage.Children.Add(RustyUi.Pair(context, new StackPanel { Spacing = 12, Children = { move, separate } }, 670));
        destinationFilter.TextChanged += (_, _) => FilterDestinations();
        destination.SelectionChanged += (_, _) => moveReport.IsEnabled = mergeEvents.IsEnabled = destination.SelectedItem != null;
        moveReport.Click += async (_, _) => await GuardAsync(() => RunAsync(() => OrganizeAsync("move")));
        mergeEvents.Click += async (_, _) => await GuardAsync(() => RunAsync(() => OrganizeAsync("merge")));
        separateReport.Click += async (_, _) => await GuardAsync(() => RunAsync(() => OrganizeAsync("separate")));
        AddPage("Organize", "\uE8B7", new ScrollViewer { Content = new Grid { Children = { manage, organizeEmpty } } }, () => ShowPageAsync(OrganizePageAsync),
            ActionButton("Back to reading", () => { GoTo(0); return Task.CompletedTask; }));
        AutomationProperties.SetName(feeds, "Saved feed addresses");
        var feedForm = new StackPanel { Spacing = 10, Children =
        {
            feedAddress, Hint("Use a final public HTTPS path without credentials, private tokens, query parameters or fragments."),
            Command("Download once…", () => DownloadAsync(false), true), downloading,
            RustyUi.Inset(Hint("Reader stays offline until you confirm a download. It never refreshes feeds in the background."))
        } };
        feedActions.Children.Add(Command("Refresh…", () => DownloadAsync(true)));
        feedActions.Children.Add(Command("Forget…", ForgetAsync));
        var saved = new StackPanel { Spacing = 10, Children = { Heading("Saved addresses"), feedInfo, feeds, feedActions } };
        var feedPage = new ScrollViewer { Content = RustyUi.Pair(Card(feedForm), Card(saved), 650, .93) };
        feedPage.SizeChanged += (_, e) => feeds.MaxHeight = Math.Max(180, e.NewSize.Height - 185);
        AddPage("Public feeds", "\uE968", feedPage, () => ShowPageAsync(FeedsAsync),
            Command("Import local files", () => ReviewAsync(false)));

        events.ItemClick += async (_, e) =>
        {
            if (e.ClickedItem is not ListViewItem { Tag: ulong id }) return;
            await GuardAsync(() => RunAsync(() => ReadAsync(id)));
            if (EventId == id && readingPage.ActualWidth < split) detail.StartBringIntoView();
        };
        reports.SelectionChanged += async (_, _) =>
        {
            if (!binding && EventId is ulong id && reports.SelectedItem is ComboBoxItem { Tag: ulong report })
                await GuardAsync(() => RunAsync(() => ReadAsync(id, report)));
        };
        view.SelectionChanged += (_, _) => { if (!binding) ShowPassages(); };
        favorite.Click += async (_, _) => await GuardAsync(() => RunAsync(ToggleSavedAsync));
        void Lookup()
        {
            if (binding) return;
            debounce.Stop();
            debounce.Start();
        }
        search.TextChanging += (_, _) => Lookup();
        search.KeyDown += (_, e) =>
        {
            if (e.Key == VirtualKey.Escape) { search.Text = ""; e.Handled = true; }
        };
        savedOnly.Checked += (_, _) => Lookup();
        savedOnly.Unchecked += (_, _) => Lookup();
        debounce.Tick += async (_, _) =>
        {
            if (busy) return;
            debounce.Stop();
            if (hostIndex != 0) return;
            await GuardAsync(() => RunAsync(() => RefreshAsync(EventId, ReportId)));
        };
        void Shortcut(VirtualKey key, Func<Task> command, bool alt = false, bool reading = false)
        {
            var accelerator = new KeyboardAccelerator
            {
                Key = key, Modifiers = alt ? VirtualKeyModifiers.Menu : VirtualKeyModifiers.Control
            };
            accelerator.Invoked += async (_, e) =>
            {
                if (busy || hostDialog || hostCheckingClose || (reading && hostIndex is not (0 or 2))) return;
                e.Handled = true;
                await GuardAsync(command);
            };
            Root.KeyboardAccelerators.Add(accelerator);
        }
        Shortcut(VirtualKey.O, () => RunAsync(() => ReviewAsync(false)));
        Shortcut(VirtualKey.N, () => { GoTo(1); publisher.Focus(FocusState.Keyboard); return Task.CompletedTask; });
        Shortcut(VirtualKey.F, () => { GoTo(0); search.Focus(FocusState.Keyboard); search.SelectAll(); return Task.CompletedTask; });
        Shortcut(VirtualKey.D, () => RunAsync(ToggleSavedAsync), reading: true);
        Shortcut(VirtualKey.Left, () => RunAsync(() => StepAsync(-1)), alt: true, reading: true);
        Shortcut(VirtualKey.Right, () => RunAsync(() => StepAsync(1)), alt: true, reading: true);
        CanClosePreviewAsync = async () => !busy && (!Draft ||
            await ConfirmAsync("Discard this report?", "Your pasted report has not been added to the library.", "Discard"));
    }

    private async Task ToggleSavedAsync()
    {
        if (!HasReport) throw new InvalidOperationException("Choose an event in the reading list.");
        await CallAsync(new { op = "save", @event = EventId, saved = !selected.GetProperty("saved").GetBoolean() });
        await RefreshAsync(EventId, ReportId);
        if (hostIndex == 2) await OrganizePageAsync();
    }

    private async Task StepAsync(int delta)
    {
        int index = reports.SelectedIndex + delta;
        if (EventId is not ulong id || index < 0 || index >= reports.Items.Count) return;
        if (reports.Items[index] is ComboBoxItem { Tag: ulong report })
        {
            GoTo(0);
            pendingPage = -1;
            await ReadAsync(id, report);
        }
    }

    private Task ShowPageAsync(Func<Task> load)
    {
        if (!busy) return RunAsync(load);
        pendingPage = hostIndex;
        return Task.CompletedTask;
    }

    private async Task RunAsync(Func<Task> action)
    {
        if (busy || hostDialog) return;
        busy = true;
        loading.Visibility = Visibility.Visible;
        events.IsEnabled = reports.IsEnabled = favorite.IsEnabled = organize.IsEnabled = feeds.IsEnabled = view.IsEnabled = false;
        olderReport.IsEnabled = newerReport.IsEnabled = false;
        feedAddress.IsReadOnly = true;
        paste.IsReadOnly = publisher.IsReadOnly = reportTitle.IsReadOnly = published.IsReadOnly = true;
        try { await action(); }
        finally
        {
            favorite.IsEnabled = organize.IsEnabled = reports.IsEnabled = HasReport;
            olderReport.IsEnabled = reports.SelectedIndex > 0;
            newerReport.IsEnabled = reports.SelectedIndex >= 0 && reports.SelectedIndex + 1 < reports.Items.Count;
            events.IsEnabled = feeds.IsEnabled = view.IsEnabled = true;
            feedAddress.IsReadOnly = false;
            paste.IsReadOnly = publisher.IsReadOnly = reportTitle.IsReadOnly = published.IsReadOnly = false;
            loading.Visibility = Visibility.Collapsed;
            busy = false;
            int page = pendingPage;
            pendingPage = -1;
            if (page >= 0 && hostIndex == page)
                DispatcherQueue.TryEnqueue(() => { if (!hostClosing && hostIndex == page) GoTo(page); });
        }
    }

    private void ReadingState(string glyph, string title, string message)
    {
        reportHeader.Visibility = Visibility.Collapsed;
        articleView.ChangeView(null, 0, null, true);
        passages.Children.Clear();
        passages.Children.Add(ReadingHint(glyph, title, message));
    }

    private async Task RefreshAsync(ulong? preferred = null, ulong? report = null, bool reload = false)
    {
        JsonElement result;
        try { result = await CallAsync(new { op = "list", query = search.Text, saved = savedOnly.IsChecked == true, reload, confirmed = reload }); }
        catch (PreviewException) when (!HasReport)
        {
            eventCount.Text = "Unavailable";
            ReadingState("\uE7BA", "Cannot open the library", "Use More → Library details and recovery to try again.");
            throw;
        }
        if (reload) comparisonOrigin = null;
        events.Items.Clear();
        foreach (var e in result.GetProperty("events").EnumerateArray())
        {
            bool saved = e.GetProperty("saved").GetBoolean();
            string source = e.GetProperty("source").ToString();
            int total = e.GetProperty("count").GetInt32();
            string count = $"{total:N0} {(total == 1 ? "report" : "reports")}";
            var name = RustyUi.Cell((saved ? "★  " : "") + e.GetProperty("title"));
            name.FontWeight = Microsoft.UI.Text.FontWeights.SemiBold;
            name.TextWrapping = TextWrapping.Wrap;
            name.MaxLines = 3;
            var info = RustyUi.Cells((RustyUi.Cell(source, muted: true), 1.35),
                (RustyUi.Cell(count, numeric: true, muted: true), 1));
            var item = new ListViewItem { Tag = e.GetProperty("id").GetUInt64(),
                Content = new StackPanel { Spacing = 4, Children = { name, info } } };
            AutomationProperties.SetName(item, $"{(saved ? "Saved, " : "")}{e.GetProperty("title")}, {source}, {count}");
            events.Items.Add(item);
            if (Equals(item.Tag, preferred)) events.SelectedItem = item;
        }
        int eventTotal = result.GetProperty("total").GetInt32();
        eventCount.Text = $"{events.Items.Count:N0} / {eventTotal:N0}";
        ToolTipService.SetToolTip(eventCount, $"{events.Items.Count:N0} of {eventTotal:N0} events");
        if (events.SelectedIndex < 0 && events.Items.Count > 0) events.SelectedIndex = 0;
        if (events.SelectedItem is ListViewItem { Tag: ulong id })
        {
            await ReadAsync(id, preferred == id ? report : null);
            return;
        }
        selected = default;
        comparisonOrigin = null;
        reports.Items.Clear();
        favorite.Content = "Save event";
        if (eventTotal == 0)
            ReadingState("\uE8F1", "Start a reading list", "Paste a report or import local news files. Reader groups related reports so you can compare their wording.");
        else if (string.IsNullOrWhiteSpace(search.Text) && savedOnly.IsChecked == true)
            ReadingState("\uE734", "No saved events", "Clear Saved only and use Save event (Ctrl+D) to keep an event here.");
        else
            ReadingState("\uE721", "No matching events", "Try another search, press Esc in the search box or clear Saved only.");
    }

    private async Task ReadAsync(ulong id, ulong? report = null)
    {
        var result = await CallAsync(new { op = "report", @event = id, report });
        binding = true;
        try
        {
            if (EventId != id || (ReportId != result.GetProperty("id").GetUInt64() && view.SelectedIndex != 4))
                view.SelectedIndex = 0;
            selected = result;
            if (comparisonOrigin is { } origin && (origin.Event != EventId || origin.Earlier != ReportId))
                comparisonOrigin = null;
            reports.Items.Clear();
            foreach (var r in result.GetProperty("reports").EnumerateArray())
            {
                var item = new ComboBoxItem { Tag = r.GetProperty("id").GetUInt64(),
                    Content = $"#{r.GetProperty("id")}  ·  {r.GetProperty("source")}  ·  {r.GetProperty("when")}" };
                ToolTipService.SetToolTip(item, r.GetProperty("title").ToString());
                reports.Items.Add(item);
                if (Equals(item.Tag, ReportId)) reports.SelectedItem = item;
            }
            favorite.Content = selected.GetProperty("saved").GetBoolean() ? "Unsave event" : "Save event";
            reportHeader.Visibility = Visibility.Visible;
            headline.Text = selected.GetProperty("article").GetProperty("title").ToString();
            ToolTipService.SetToolTip(headline, headline.Text);
            metadata.Text = $"{selected.GetProperty("source")}  ·  {selected.GetProperty("when")}  ·  Report {reports.SelectedIndex + 1} of {reports.Items.Count}";
            ToolTipService.SetToolTip(reports, metadata.Text);
            ShowPassages();
        }
        finally { binding = false; }
    }

    private void ShowPassages()
    {
        if (!HasReport) return;
        articleView.ChangeView(null, 0, null, true);
        passages.Children.Clear();
        var article = selected.GetProperty("article");
        if (view.SelectedIndex == 4)
        {
            comparison.Text = $"Original source: {article.GetProperty("source")}";
            ShowFullReport(article);
            return;
        }
        int repeated = 0, changes = 0, index = 0;
        bool baseline = selected.GetProperty("baseline").GetBoolean();
        foreach (var detail in selected.GetProperty("passages").EnumerateArray())
        {
            int passage = index++;
            int repeats = detail.GetProperty("repeats").GetInt32();
            bool changed = detail.GetProperty("changed").GetBoolean();
            if (repeats > 0) repeated++;
            if (changed) changes++;
            if ((view.SelectedIndex == 1 && repeats > 0) || (view.SelectedIndex == 2 && repeats == 0) || (view.SelectedIndex == 3 && !changed)) continue;
            var block = new StackPanel { Spacing = 6 };
            if (!baseline)
            {
                string label = repeats == 0 ? "New" : $"Repeated in {repeats} earlier";
                var status = RustyUi.Toolbar(RustyUi.Badge(label));
                if (changed) status.Children.Add(RustyUi.Badge("Numbers or negation differ"));
                block.Children.Add(status);
            }
            string text = detail.GetProperty("text").ToString();
            block.Children.Add(Paragraph(text));
            int n = detail.GetProperty("matches").GetInt32();
            if (n > 0)
            {
                var earlier = detail.GetProperty("primary");
                ulong earlierId = earlier.GetProperty("report").GetUInt64();
                var actions = RustyUi.Toolbar(Command($"Read #{earlierId}", () => OpenEarlierAsync(earlierId)),
                    Command($"Compare all ({n})", () => EvidenceAsync(passage, text)));
                passages.Children.Add(RustyUi.Pair(block, EarlierPassage(earlier, "excerpt", actions), 700));
            }
            else passages.Children.Add(block);
        }
        if (passages.Children.Count == 0) passages.Children.Add(ReadingHint("\uE71C", "No matching passages",
            "Choose All passages to reset the comparison filter or Full report to read the complete text."));
        string counts = baseline ? "First report · Baseline." :
            $"{index - repeated} new  ·  {repeated} repeated  ·  {changes} changes. Wording matches are not fact checks.";
        comparison.Text = (selected.GetProperty("partial").GetBoolean() ? "Partial comparison · See Full report for the rest. " : "") + counts;
    }

    private static Border EarlierPassage(JsonElement item, string field, FrameworkElement actions)
    {
        var relation = RustyUi.Cell(item.GetProperty("relation").ToString());
        relation.FontWeight = Microsoft.UI.Text.FontWeights.SemiBold;
        var excerpt = Paragraph(item.GetProperty(field).ToString());
        excerpt.FontSize = 15;
        return RustyUi.Inset(new StackPanel { Spacing = 6, Children =
        {
            relation, Hint($"{item.GetProperty("source")}  ·  {item.GetProperty("when")}"), excerpt, actions
        } });
    }

    private async Task EvidenceAsync(int passage, string text)
    {
        var history = new StackPanel { Spacing = 12 };
        history.Children.Add(Hint("Selected passage"));
        history.Children.Add(Paragraph(text));
        ulong? read = null;
        var dialog = new ContentDialog { XamlRoot = Root.XamlRoot, RequestedTheme = Root.RequestedTheme, Title = "Earlier coverage", CloseButtonText = "Close",
            Content = new ScrollViewer { Content = history, MaxHeight = 420 } };
        int start = 0;
        var more = new Button { Content = "More matches" };
        more.Click += async (_, _) =>
        {
            more.IsEnabled = false;
            try { await GuardAsync(LoadAsync); }
            finally { more.IsEnabled = true; }
        };
        async Task LoadAsync()
        {
            var data = await CallAsync(new { op = "history", @event = EventId, report = ReportId, passage, start });
            if (start > 0) history.Children.Remove(more);
            foreach (var item in data.GetProperty("earlier").EnumerateArray())
            {
                ulong id = item.GetProperty("report").GetUInt64();
                var open = new Button { Content = $"Read report #{id}" };
                open.Click += (_, _) => { read = id; dialog.Hide(); };
                history.Children.Add(EarlierPassage(item, "text", open));
                start++;
            }
            int remaining = data.GetProperty("total").GetInt32() - start;
            if (remaining > 0)
            {
                more.Content = $"More matches  ·  {remaining:N0} remaining";
                history.Children.Add(more);
            }
        }
        await LoadAsync();
        await ShowReaderDialogAsync(dialog);
        if (read is ulong selectedReport) await OpenEarlierAsync(selectedReport);
    }

    private Task ReviewFilesAsync(string[] paths) => busy
        ? throw new InvalidOperationException("Finish reading or importing the current reports before trying another selection.")
        : RunAsync(() => ReviewAsync(false, paths));

    private async Task ReviewAsync(bool pasted, string[]? paths = null)
    {
        JsonElement result;
        if (pasted)
        {
            result = await CallAsync(new { op = "paste", source = publisher.Text, title = reportTitle.Text, date = published.Text, body = paste.Text });
        }
        else
        {
            if (paths == null)
            {
                var picker = new Microsoft.Windows.Storage.Pickers.FileOpenPicker(AppWindow.Id);
                foreach (var extension in new[] { ".rss", ".atom", ".xml", ".rdf", ".txt", ".md", ".html", ".htm" }) picker.FileTypeFilter.Add(extension);
                var files = await picker.PickMultipleFilesAsync();
                if (files == null || files.Count == 0) return;
                paths = files.Select(f => f.Path).ToArray();
            }
            if (!LocalInputPaths(paths))
                throw new InvalidOperationException("Select up to 64 files on local drives.");
            result = await CallAsync(new { op = "files", paths });
        }
        await ReviewBatchAsync(result, pasted);
    }

    private async Task ReviewBatchAsync(JsonElement result, bool pasted)
    {
        string? address = result.GetProperty("address").GetString();
        bool canRemember = address != null && !result.GetProperty("saved").GetBoolean();
        var remember = new CheckBox { Content = "Save address for manual refresh", Visibility = ShowIf(canRemember) };
        var reviews = new ListView { SelectionMode = ListViewSelectionMode.Multiple, MaxHeight = 280,
            ItemContainerStyle = StyleFor("ResultItem") };
        AutomationProperties.SetName(reviews, "Select reports to add");
        int duplicates = 0;
        foreach (var item in result.GetProperty("articles").EnumerateArray())
        {
            bool duplicate = item.GetProperty("duplicate").GetBoolean();
            if (duplicate) duplicates++;
            var title = RustyUi.Cell(item.GetProperty("title").ToString());
            title.TextWrapping = TextWrapping.Wrap;
            title.FontWeight = Microsoft.UI.Text.FontWeights.SemiBold;
            var excerpt = Paragraph(item.GetProperty("excerpt").ToString());
            excerpt.FontSize = 14;
            excerpt.LineHeight = 20;
            var entry = new ListViewItem
            {
                Tag = reviews.Items.Count, IsEnabled = !duplicate,
                Content = new StackPanel { Spacing = 4, Children =
                {
                    title, Hint((duplicate ? "Already imported  ·  " : "") +
                        $"{item.GetProperty("source")}  ·  {item.GetProperty("when").GetString() ?? "Import time"}"),
                    RustyUi.Cell(item.GetProperty("origin").ToString(), muted: true), excerpt
                } }
            };
            ToolTipService.SetToolTip(entry, item.GetProperty("origin").ToString());
            reviews.Items.Add(entry);
            if (!duplicate) reviews.SelectedItems.Add(entry);
        }
        var warnings = string.Join("\n", result.GetProperty("warnings").EnumerateArray().Select(w => w.ToString()));
        var addressLabel = Hint(address ?? "");
        addressLabel.Visibility = ShowIf(address != null);
        if (address != null) ToolTipService.SetToolTip(addressLabel, address);
        var all = new Button { Content = "Select new" };
        all.Click += (_, _) =>
        {
            reviews.SelectedItems.Clear();
            foreach (var row in reviews.Items.OfType<ListViewItem>().Where(i => i.IsEnabled)) reviews.SelectedItems.Add(row);
        };
        var none = new Button { Content = "Clear selection" };
        none.Click += (_, _) => reviews.SelectedItems.Clear();
        var form = new StackPanel { Spacing = 9, Children =
        {
            addressLabel, remember,
            new ScrollViewer { Content = Paragraph(warnings), MaxHeight = 90, Visibility = ShowIf(warnings.Length > 0) },
            RustyUi.Toolbar(all, none, RustyUi.Badge($"{duplicates} already added")), reviews
        } };
        var prompt = new ContentDialog
        {
            XamlRoot = Root.XamlRoot, RequestedTheme = Root.RequestedTheme, Title = $"Review {reviews.Items.Count} {(reviews.Items.Count == 1 ? "report" : "reports")}",
            Content = new ScrollViewer { Content = form, MaxHeight = 440 },
            PrimaryButtonText = "Add selected", CloseButtonText = "Cancel", IsPrimaryButtonEnabled = reviews.SelectedItems.Count > 0
        };
        void Update()
        {
            int count = reviews.SelectedItems.Count;
            prompt.IsPrimaryButtonEnabled = count > 0 || remember.IsChecked == true;
            prompt.PrimaryButtonText = count > 0 ? $"Add {count} {(count == 1 ? "report" : "reports")}" :
                remember.IsChecked == true ? "Save address" : "Add selected";
        }
        reviews.SelectionChanged += (_, _) => Update();
        remember.Click += (_, _) => Update();
        Update();
        var answer = await ShowReaderDialogAsync(prompt);
        if (answer != ContentDialogResult.Primary) { await CallAsync(new { op = "cancel" }); return; }
        var indices = reviews.SelectedItems.OfType<ListViewItem>().Select(item => (int)item.Tag).ToArray();
        var added = await CallAsync(new { op = "add", indices, confirmed = true, remember = remember.IsChecked == true });
        if (pasted) paste.Text = publisher.Text = reportTitle.Text = published.Text = "";
        if (indices.Length == 0)
        {
            await FeedsAsync();
            Notify("Saved the address for manual refresh.", InfoBarSeverity.Success);
            return;
        }
        await AfterChangeAsync(added);
    }

    private async Task FeedsAsync()
    {
        var result = await CallAsync(new { op = "feeds" });
        feeds.Items.Clear();
        foreach (var address in result.EnumerateArray())
            feeds.Items.Add(new ListViewItem { Tag = address.ToString(), Content = new TextBlock
                { Text = address.ToString(), TextWrapping = TextWrapping.Wrap }, HorizontalContentAlignment = HorizontalAlignment.Stretch });
        feeds.Visibility = feedActions.Visibility = ShowIf(feeds.Items.Count > 0);
        feedInfo.Text = feeds.Items.Count == 0 ? "Save an address while reviewing a download. Local imports never subscribe you." :
            "Select a feed to refresh it once or remove its shortcut. Forgetting a feed keeps its reports.";
        if (feeds.Items.Count > 0) feeds.SelectedIndex = 0;
    }

    private string SelectedFeed() => feeds.SelectedItem is ListViewItem { Tag: string address }
        ? address : throw new InvalidOperationException("Select a saved address.");

    private async Task DownloadAsync(bool saved)
    {
        string input = saved ? SelectedFeed() : feedAddress.Text;
        var review = await CallAsync(new { op = "prepareFeed", address = input, saved });
        string address = review.GetProperty("address").ToString();
        var warning = Layout(-1, Paragraph("The publisher can see your IP address and this path. No library data is sent."),
            RustyUi.Inset(new ScrollViewer { MaxHeight = 170, Content = Paragraph(address) }),
            Paragraph("Only confirm a public path with no private tokens. Redirects are not followed. Review entries before adding them."));
        var prompt = new ContentDialog
        {
            XamlRoot = Root.XamlRoot, RequestedTheme = Root.RequestedTheme, Title = "Contact this public feed?",
            Content = new ScrollViewer { Content = warning, MaxHeight = 390 },
            PrimaryButtonText = "Download once", CloseButtonText = "Cancel", DefaultButton = ContentDialogButton.Close
        };
        var answer = await ShowReaderDialogAsync(prompt);
        if (answer != ContentDialogResult.Primary)
        {
            await CallAsync(new { op = "cancel" });
            return;
        }
        JsonElement batch;
        downloading.Visibility = Visibility.Visible;
        try { batch = await CallAsync(new { op = "download", address, confirmed = true }); }
        finally { downloading.Visibility = Visibility.Collapsed; }
        await ReviewBatchAsync(batch, false);
    }

    private async Task ForgetAsync()
    {
        string address = SelectedFeed();
        if (!await ConfirmAsync("Forget this feed?", $"{address}\nReports and their original source information will be kept.", "Forget")) return;
        await CallAsync(new { op = "forget", address, confirmed = true });
        await FeedsAsync();
    }

    private async Task PreviousAsync()
    {
        var result = await CallAsync(new { op = "previous" });
        if (!result.GetProperty("available").GetBoolean()) throw new InvalidOperationException("No library change in this session.");
        bool redo = result.GetProperty("redo").GetBoolean();
        string verb = redo ? "Redo" : "Undo";
        if (!await ConfirmAsync($"{verb} the last library change?", "Only Reader’s local library will change. Original files are unaffected.", verb)) return;
        await AfterChangeAsync(await CallAsync(new { op = redo ? "redo" : "undo", confirmed = true }));
    }

    private async Task ShareAsync(bool export)
    {
        if (!HasReport) throw new InvalidOperationException("Choose a report.");
        var response = await CallAsync(new { op = "citation", @event = EventId, report = ReportId });
        string citation = response.GetProperty("text").ToString();
        if (export)
        {
            var picker = new Microsoft.Windows.Storage.Pickers.FileSavePicker(AppWindow.Id)
            {
                SuggestedFileName = "Reader report", DefaultFileExtension = ".txt"
            };
            picker.FileTypeChoices.Add("Report and source information", new List<string> { ".txt" });
            if ((await picker.PickSaveFileAsync())?.Path is not string path) return;
            if (!LocalInputPaths([path])) throw new InvalidOperationException("Choose a local file.");
            await CallAsync(new { op = "export", @event = EventId, report = ReportId, path });
            Notify("Saved a new report with its citation.", InfoBarSeverity.Success);
        }
        else
        {
            if (!await ConfirmAsync("Copy citation including source details?", citation + "\nClipboard history may retain a copy.", "Copy")) return;
            var data = new DataPackage();
            data.SetText(citation);
            Clipboard.SetContent(data);
        }
    }

    private async Task OrganizePageAsync()
    {
        manage.Visibility = ShowIf(HasReport);
        organizeEmpty.Visibility = ShowIf(!HasReport);
        if (!HasReport) return;
        groupName.Text = selected.GetProperty("title").ToString();
        placement.Text = selected.GetProperty("reason").ToString();
        provenance.Text = $"Report #{ReportId}  ·  {selected.GetProperty("source")}  ·  {selected.GetProperty("article").GetProperty("title")}";
        separateReport.IsEnabled = reports.Items.Count > 1;
        destinations.Clear();
        destinationFilter.Text = "";
        FilterDestinations();
        var all = await CallAsync(new { op = "list" });
        foreach (var e in all.GetProperty("events").EnumerateArray())
        {
            ulong id = e.GetProperty("id").GetUInt64();
            if (id != EventId) destinations.Add((id, $"#{id}  ·  {e.GetProperty("title")}  ·  {e.GetProperty("count")} reports  ·  {e.GetProperty("source")}"));
        }
        FilterDestinations();
    }

    private void FilterDestinations()
    {
        destination.Items.Clear();
        moveReport.IsEnabled = mergeEvents.IsEnabled = false;
        string query = destinationFilter.Text.Trim();
        foreach (var (id, description) in destinations)
        {
            if (!description.Contains(query, StringComparison.OrdinalIgnoreCase)) continue;
            var item = new ComboBoxItem { Tag = id, Content = description };
            ToolTipService.SetToolTip(item, description);
            destination.Items.Add(item);
        }
        destinationFilter.IsEnabled = destinations.Count > 0;
        destination.IsEnabled = destination.Items.Count > 0;
        destination.PlaceholderText = destinations.Count == 0 ? "No other events yet" :
            destination.IsEnabled ? "Choose an event" : "No matching events";
    }

    private async Task LabelAsync(bool source)
    {
        var input = new TextBox { Header = source ? "Source label (clear for original)" : "Event name",
            MaxLength = source ? 100 : 200, Text = selected.GetProperty(source ? "source" : "title").ToString() };
        var dialog = new ContentDialog { XamlRoot = Root.XamlRoot, RequestedTheme = Root.RequestedTheme, Title = source ? "Edit source" : "Rename event",
            Content = input, PrimaryButtonText = "Save", CloseButtonText = "Cancel" };
        if (await ShowReaderDialogAsync(dialog) != ContentDialogResult.Primary) return;
        await CallAsync(new { op = source ? "relabel" : "rename", @event = EventId, report = ReportId, value = input.Text });
        if (EventId is ulong id) await ReadAsync(id, ReportId);
        await OrganizePageAsync();
    }

    private async Task OrganizeAsync(string op)
    {
        var target = destination.SelectedItem as ComboBoxItem;
        if ((op == "move" || op == "merge") && target == null) throw new InvalidOperationException("Choose the destination event.");
        string question = op switch
        {
            "move" => "Move this report to another event?",
            "merge" => $"Merge all {reports.Items.Count} reports into another event?",
            "separate" => "Start a separate event from this report?",
            _ => "Remove this report from Reader?"
        };
        string detail = op is "move" or "merge" ? $"Destination: {target?.Content}" : provenance.Text;
        if (!await ConfirmAsync(question, $"{detail}\n\nOnly the local library changes. Events with no reports are removed.", "Continue")) return;
        var result = await CallAsync(new { op, @event = EventId, report = ReportId, destination = target?.Tag, confirmed = true });
        await AfterChangeAsync(result, op == "remove" ? EventId : null);
    }

    private async Task AfterChangeAsync(JsonElement result, ulong? keepEvent = null)
    {
        if (keepEvent == null)
        {
            binding = true;
            search.Text = "";
            savedOnly.IsChecked = false;
            binding = false;
        }
        debounce.Stop();
        view.SelectedIndex = 0;
        ulong? Id(string name) => result.GetProperty(name).ValueKind == JsonValueKind.Number ? result.GetProperty(name).GetUInt64() : null;
        GoTo(0);
        pendingPage = -1;
        await RefreshAsync(Id("event") ?? keepEvent, Id("report"));
        Notify(result.GetProperty("message").ToString(), InfoBarSeverity.Success);
    }

    partial void OnPreviewClosed() => debounce.Stop();
}
